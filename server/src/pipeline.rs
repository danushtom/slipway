//! Reads pipeline files. What they may contain is described in docs/PIPELINES.md.

use std::collections::{BTreeMap, HashSet};

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};

/// Where a repository keeps its pipeline.
pub const FILE: &str = ".slipway.yml";
const MAX_JOBS: usize = 50;
const MAX_STEPS: usize = 50;
const DEFAULT_IMAGE: &str = "debian:stable-slim";

pub struct Pipeline {
    pub name: String,
    on: On,
    /// In the order they are written.
    pub jobs: Vec<Job>,
}

pub struct Job {
    pub key: String,
    pub needs: Vec<String>,
    /// Branches it runs on. Empty means all of them.
    only: Vec<String>,
    pub environment: Option<String>,
    pub spec: JobSpec,
}

/// What a runner has to do.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobSpec {
    pub image: String,
    pub steps: Vec<Step>,
    pub variables: BTreeMap<String, String>,
    /// Names of the secrets it gets.
    pub secrets: Vec<String>,
    /// Files and folders to keep.
    pub artifacts: Vec<String>,
    pub timeout_minutes: i64,
    /// Only runners with this label may take it.
    pub runs_on: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub run: String,
}

/// Which branches something applies to.
#[derive(Default)]
enum Branches {
    #[default]
    None,
    All,
    Some(Vec<String>),
}

struct On {
    push: Branches,
    pull_request: Branches,
}

// ---- As written ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: Option<String>,
    on: Option<OnFile>,
    #[serde(default)]
    variables: BTreeMap<String, Scalar>,
    jobs: IndexMap<String, JobFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnFile {
    #[serde(default)]
    push: Branches,
    #[serde(default)]
    pull_request: Branches,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobFile {
    image: Option<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    needs: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    only: Vec<String>,
    environment: Option<String>,
    #[serde(default)]
    variables: BTreeMap<String, Scalar>,
    #[serde(default, deserialize_with = "one_or_many")]
    secrets: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    artifacts: Vec<String>,
    timeout: Option<i64>,
    runs_on: Option<String>,
    steps: Vec<StepFile>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StepFile {
    Short(String),
    Full(FullStep),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FullStep {
    name: Option<String>,
    run: String,
}

/// `PORT: 80` and `DEBUG: true` are text to a program, whatever YAML thinks.
#[derive(Deserialize)]
#[serde(untagged)]
enum Scalar {
    Bool(bool),
    Whole(i64),
    Number(f64),
    Text(String),
}

impl Scalar {
    fn text(self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Whole(value) => value.to_string(),
            Self::Number(value) => value.to_string(),
            Self::Text(value) => value,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

fn one_or_many<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(value) => vec![value],
        OneOrMany::Many(values) => values,
    })
}

impl<'de> Deserialize<'de> for Branches {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Switch(bool),
            One(String),
            Many(Vec<String>),
        }
        // `push:` with nothing after it means any push.
        Ok(match Option::<Written>::deserialize(deserializer)? {
            None | Some(Written::Switch(true)) => Self::All,
            Some(Written::Switch(false)) => Self::None,
            Some(Written::One(branch)) => Self::Some(vec![branch]),
            Some(Written::Many(branches)) => Self::Some(branches),
        })
    }
}

// ---- Reading and checking ----

/// Whether a branch is one of these. "release/*" stands for a whole folder, "*" for all.
pub fn covers(patterns: &[String], branch: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| match pattern.strip_suffix('*') {
            Some(start) => branch.starts_with(start),
            None => pattern == branch,
        })
}

impl Branches {
    fn cover(&self, branch: &str) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Some(patterns) => covers(patterns, branch),
        }
    }
}

impl Job {
    pub fn runs_for(&self, branch: &str) -> bool {
        self.only.is_empty() || covers(&self.only, branch)
    }
}

/// Names of variables and secrets, as shells accept them.
pub fn is_variable(name: &str) -> bool {
    name.len() <= 100
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Names of jobs, environments and labels.
pub fn is_name(name: &str) -> bool {
    (1..=60).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn is_image(image: &str) -> bool {
    image.len() <= 300
        && image.starts_with(|c: char| c.is_ascii_alphanumeric())
        && image
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c))
}

fn read<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_yaml_ng::from_str(text).map_err(|e| e.to_string())
}

fn variables(written: BTreeMap<String, Scalar>) -> Result<BTreeMap<String, String>, String> {
    if let Some(name) = written.keys().find(|name| !is_variable(name)) {
        return Err(format!("\"{name}\" can't be the name of a variable"));
    }
    Ok(written
        .into_iter()
        .map(|(name, value)| (name, value.text()))
        .collect())
}

impl Pipeline {
    /// Reads a pipeline file, or says what is wrong with it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: File = read(text)?;
        if file.jobs.is_empty() || file.jobs.len() > MAX_JOBS {
            return Err(format!("a pipeline needs from 1 to {MAX_JOBS} jobs"));
        }
        let shared = variables(file.variables)?;
        let names: HashSet<String> = file.jobs.keys().cloned().collect();
        let mut jobs = Vec::new();
        for (key, job) in file.jobs {
            jobs.push(
                Job::check(&key, job, &shared, &names).map_err(|e| format!("job {key}: {e}"))?,
            );
        }
        no_circles(&jobs)?;
        let on = file.on.unwrap_or(OnFile {
            push: Branches::All,
            pull_request: Branches::None,
        });
        Ok(Self {
            name: file
                .name
                .unwrap_or_else(|| "Pipeline".into())
                .chars()
                .take(100)
                .collect(),
            on: On {
                push: on.push,
                pull_request: on.pull_request,
            },
            jobs,
        })
    }

    pub fn runs_on_push(&self, branch: &str) -> bool {
        self.on.push.cover(branch)
    }

    pub fn runs_on_pull(&self, target: &str) -> bool {
        self.on.pull_request.cover(target)
    }
}

impl Job {
    fn check(
        key: &str,
        job: JobFile,
        shared: &BTreeMap<String, String>,
        names: &HashSet<String>,
    ) -> Result<Self, String> {
        if !is_name(key) {
            return Err("a name can have letters, digits, hyphens, dots and underscores".into());
        }
        if let Some(missing) = job.needs.iter().find(|need| !names.contains(*need)) {
            return Err(format!("needs {missing}, which is not there"));
        }
        if job.steps.is_empty() || job.steps.len() > MAX_STEPS {
            return Err(format!("needs from 1 to {MAX_STEPS} steps"));
        }
        let image = job.image.unwrap_or_else(|| DEFAULT_IMAGE.into());
        if !is_image(&image) {
            return Err(format!("\"{image}\" is not an image"));
        }
        for name in [&job.environment, &job.runs_on].into_iter().flatten() {
            if !is_name(name) {
                return Err(format!("\"{name}\" can't be used as a name"));
            }
        }
        if let Some(name) = job.secrets.iter().find(|name| !is_variable(name)) {
            return Err(format!("\"{name}\" can't be the name of a secret"));
        }
        if job.artifacts.len() > 10 {
            return Err("can keep at most 10 artifacts".into());
        }
        let outside = |path: &&String| {
            let path = path.trim_end_matches('/');
            path.is_empty()
                || path.starts_with(['/', '-'])
                || path.contains(['\\', ':', '\0', '\n'])
                || path.split('/').any(|part| part == "..")
        };
        if let Some(path) = job.artifacts.iter().find(outside) {
            return Err(format!("\"{path}\" is not a path inside the repository"));
        }
        let timeout = job.timeout.unwrap_or(60);
        if !(1..=360).contains(&timeout) {
            return Err("timeout must be from 1 to 360 minutes".into());
        }
        let steps = job.steps.into_iter().map(|step| match step {
            StepFile::Short(run) => (None, run),
            StepFile::Full(step) => (step.name, step.run),
        });
        let steps = steps.map(|(name, run)| Step {
            // Without a name, a step is known by its first line.
            name: name
                .unwrap_or_else(|| run.trim().lines().next().unwrap_or("").into())
                .chars()
                .take(100)
                .collect(),
            run,
        });
        let mut all = shared.clone();
        all.extend(variables(job.variables)?);
        Ok(Self {
            key: key.to_owned(),
            needs: job.needs,
            only: job.only,
            environment: job.environment,
            spec: JobSpec {
                image,
                steps: steps.collect(),
                variables: all,
                secrets: job.secrets,
                artifacts: job.artifacts,
                timeout_minutes: timeout,
                runs_on: job.runs_on,
            },
        })
    }
}

/// Jobs that wait for each other would wait forever.
fn no_circles(jobs: &[Job]) -> Result<(), String> {
    let mut ready: HashSet<&str> = HashSet::new();
    while ready.len() < jobs.len() {
        let before = ready.len();
        for job in jobs {
            if job.needs.iter().all(|need| ready.contains(need.as_str())) {
                ready.insert(&job.key);
            }
        }
        if ready.len() == before {
            let stuck: Vec<_> = jobs
                .iter()
                .filter(|j| !ready.contains(j.key.as_str()))
                .map(|j| j.key.as_str())
                .collect();
            return Err(format!(
                "these jobs wait for each other: {}",
                stuck.join(", ")
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "
name: Build
on:
  push: [main, release/*]
  pull_request:
variables: { PORT: 80, DEBUG: true, NAME: web }
jobs:
  test:
    image: node:24
    steps:
      - npm test
      - { name: Report, run: \"echo a\\necho b\" }
    artifacts: coverage/
  deploy:
    needs: test
    only: main
    environment: production
    secrets: [DEPLOY_KEY]
    variables: { PORT: 443 }
    steps: [./deploy.sh]
";

    #[test]
    fn files_are_read_as_written() {
        let pipeline = Pipeline::parse(GOOD).unwrap();
        assert_eq!(pipeline.name, "Build");
        assert!(pipeline.runs_on_push("release/2") && !pipeline.runs_on_push("feature"));
        assert!(pipeline.runs_on_pull("anything"));
        let [test, deploy] = &pipeline.jobs[..] else {
            panic!("two jobs")
        };
        assert_eq!(test.spec.steps[0].name, "npm test");
        assert_eq!(test.spec.variables["DEBUG"], "true");
        assert_eq!(deploy.spec.variables["PORT"], "443");
        assert_eq!(deploy.spec.image, DEFAULT_IMAGE);
        assert!(deploy.runs_for("main") && !deploy.runs_for("feature"));
        let plain = Pipeline::parse("jobs: { a: { steps: [ls] } }").unwrap();
        assert!(plain.runs_on_push("any") && !plain.runs_on_pull("main"));
    }

    #[test]
    fn mistakes_are_explained() {
        let job = |inside: &str| format!("jobs: {{ a: {{ {inside} }} }}");
        for (text, part) in [
            ("jobs: {}".into(), "from 1 to 50 jobs"),
            ("jobs: [".into(), "line"),
            ("steps: [ls]".into(), "unknown field"),
            (job("steps: []"), "job a: needs from 1"),
            (job("steps: [ls], needs: b"), "needs b, which is not there"),
            (job("steps: [ls], needs: a"), "wait for each other: a"),
            (job("steps: [ls], image: --privileged"), "is not an image"),
            (job("steps: [ls], artifacts: ../x"), "not a path inside"),
            (job("steps: [ls], artifacts: /etc"), "not a path inside"),
            (job("steps: [ls], timeout: 0"), "timeout"),
            (
                job("steps: [ls], variables: { \"A B\": 1 }"),
                "name of a variable",
            ),
            (job("steps: [ls], stepps: 1"), "unknown field"),
        ] {
            let error = Pipeline::parse(&text).err().unwrap_or_default();
            assert!(error.contains(part), "{text}: {error}");
        }
    }
}
