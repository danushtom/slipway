//! People, states, sprints and fields go by name here, as a model can't do much with ids.
//! This turns the names into ids and back.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::context::{Answer, Context, Trouble};

pub struct Place {
    pub org: String,
    pub key: String,
}

impl Place {
    /// An address of the API within the project.
    pub fn at(&self, rest: &str) -> String {
        format!("/orgs/{}/projects/{}{rest}", self.org, self.key)
    }

    /// A page of the project for people to open.
    pub fn link(&self, context: &Context, rest: &str) -> String {
        format!("{}/o/{}/p/{}/{rest}", context.base_url, self.org, self.key)
    }
}

#[derive(Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub email: String,
    pub role: String,
    #[serde(default)]
    pub position: String,
}

#[derive(Deserialize)]
pub struct State {
    pub id: String,
    pub name: String,
    pub category: String,
    #[serde(default)]
    pub next: Vec<String>,
}

#[derive(Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize)]
pub struct Field {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub options: Vec<Choice>,
    #[serde(default)]
    pub types: Vec<String>,
}

#[derive(Deserialize)]
pub struct About {
    pub name: String,
    pub description: String,
    pub role: String,
    pub members: Vec<Person>,
    pub states: Vec<State>,
    pub fields: Vec<Field>,
}

#[derive(Deserialize)]
pub struct Sprint {
    pub id: String,
    pub name: String,
    pub goal: String,
    pub start: String,
    pub end: String,
}

pub struct Project {
    pub place: Place,
    pub about: About,
    pub sprints: Vec<Sprint>,
    me: String,
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Urgent,
    High,
    Normal,
    Low,
}

impl Priority {
    const NAMES: [&str; 4] = ["urgent", "high", "normal", "low"];

    pub fn number(self) -> i64 {
        self as i64 + 1
    }

    pub fn name(number: &Value) -> Option<&'static str> {
        let at = usize::try_from(number.as_i64()? - 1).ok()?;
        Self::NAMES.get(at).copied()
    }

    pub fn read(text: &str) -> Option<i64> {
        let at = Self::NAMES
            .iter()
            .position(|name| name.eq_ignore_ascii_case(text));
        let number = text.parse().ok().filter(|n| (1..=4).contains(n));
        at.map(|at| at as i64 + 1).or(number)
    }
}

/// What today is, as the server sees it.
pub fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Leaves out what is empty, which says nothing and takes up room.
pub fn compact(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let full = |value: &Value| match value {
                Value::Null => false,
                Value::String(text) => !text.is_empty(),
                Value::Array(list) => !list.is_empty(),
                Value::Object(map) => !map.is_empty(),
                _ => true,
            };
            let map = map.into_iter().map(|(name, value)| (name, compact(value)));
            Value::Object(map.filter(|(_, value)| full(value)).collect())
        }
        Value::Array(list) => list.into_iter().map(compact).collect(),
        other => other,
    }
}

impl Project {
    pub fn new(place: Place, about: About, sprints: Vec<Sprint>, me: String) -> Self {
        Self {
            place,
            about,
            sprints,
            me,
        }
    }

    pub fn key(&self, number: i64) -> String {
        format!("{}-{number}", self.place.key)
    }

    /// The number in a key of this project.
    pub fn number(&self, key: &str) -> Answer<i64> {
        let number = match key.trim().rsplit_once('-') {
            // The organisation can be in front of it.
            Some((before, number)) => {
                let before = before.rsplit('/').next().unwrap_or(before);
                same(before, &self.place.key).then_some(number)
            }
            None => Some(key.trim().trim_start_matches('#')),
        };
        let number = number.and_then(|n| n.parse().ok()).filter(|n| *n > 0);
        number.ok_or_else(|| {
            let example = self.key(12);
            Trouble(format!(
                "{key} is not an item of this project. One looks like {example}."
            ))
        })
    }

    pub fn person(&self, name: &str) -> Answer<&Person> {
        let members = &self.about.members;
        if same(name, "me") {
            return members.iter().find(|p| p.id == self.me).ok_or_else(|| {
                "You are not a member of this project, so nothing can be assigned to you.".into()
            });
        }
        let name = name.trim_start_matches('@');
        // Exports write "Name <email>".
        let email = name
            .split_once('<')
            .and_then(|(_, rest)| rest.strip_suffix('>'));
        let is = |p: &&Person| same(&p.email, email.unwrap_or(name)) || same(&p.name, name);
        if let Some(person) = members.iter().find(is) {
            return Ok(person);
        }
        // A first name will do when nobody else has it.
        let first = |p: &&Person| p.name.split(' ').any(|word| same(word, name));
        let mut found = members.iter().filter(first);
        if let (Some(person), None) = (found.next(), found.next()) {
            return Ok(person);
        }
        let names = members.iter().map(|p| p.name.as_str());
        Err(unknown("person", name, names))
    }

    pub fn state(&self, name: &str) -> Answer<&State> {
        let states = &self.about.states;
        let found = states.iter().find(|s| same(&s.name, name) || s.id == name);
        found.ok_or_else(|| unknown("state", name, states.iter().map(|s| s.name.as_str())))
    }

    pub fn sprint(&self, name: &str) -> Answer<&Sprint> {
        let today = today();
        let found = if same(name, "current") {
            self.sprints
                .iter()
                .find(|s| s.start <= today && s.end >= today)
        } else if same(name, "next") {
            self.sprints
                .iter()
                .filter(|s| s.start > today)
                .min_by(|a, b| a.start.cmp(&b.start))
        } else {
            self.sprints
                .iter()
                .find(|s| same(&s.name, name) || s.id == name)
        };
        found.ok_or_else(|| unknown("sprint", name, self.sprints.iter().map(|s| s.name.as_str())))
    }

    pub fn field(&self, name: &str) -> Answer<&Field> {
        let fields = &self.about.fields;
        let found = fields.iter().find(|f| same(&f.name, name) || f.id == name);
        found.ok_or_else(|| unknown("field", name, fields.iter().map(|f| f.name.as_str())))
    }

    /// Values of the project's own fields, by id.
    pub fn fields(&self, values: BTreeMap<String, Value>) -> Answer<Map<String, Value>> {
        let mut found = Map::new();
        for (name, value) in values {
            let field = self.field(&name)?;
            let value = match (field.kind.as_str(), value) {
                (_, Value::String(text)) if text.trim().is_empty() => Value::Null,
                ("choice", Value::String(name)) => {
                    let option = field.options.iter().find(|o| same(&o.name, &name));
                    let names = field.options.iter().map(|o| o.name.as_str());
                    option
                        .ok_or_else(|| unknown("option", &name, names))?
                        .id
                        .clone()
                        .into()
                }
                ("number", Value::String(text)) => {
                    let number: f64 = text
                        .trim()
                        .parse()
                        .map_err(|_| Trouble(format!("{name} must be a number, not {text}.")))?;
                    number.into()
                }
                (_, value) => value,
            };
            found.insert(field.id.clone(), value);
        }
        Ok(found)
    }

    /// Ids of members a text names as "@Their Name".
    pub fn mentions(&self, text: &str) -> Vec<&str> {
        let named = |p: &&Person| text.contains(&format!("@{}", p.name));
        self.about
            .members
            .iter()
            .filter(named)
            .take(20)
            .map(|p| p.id.as_str())
            .collect()
    }

    pub fn person_name(&self, id: &Value) -> Option<&str> {
        let id = id.as_str()?;
        let person = self.about.members.iter().find(|p| p.id == id);
        Some(person.map_or("someone who has left", |p| p.name.as_str()))
    }

    pub fn state_name(&self, id: &Value) -> Option<&str> {
        let state = self.about.states.iter().find(|s| *id == s.id.as_str());
        Some(state?.name.as_str())
    }

    /// An item in the words of the project.
    pub fn show(&self, item: &Value) -> Value {
        let sprint = item["sprint_id"].as_str();
        let sprint = sprint.and_then(|id| self.sprints.iter().find(|s| s.id == id));
        let own = self.about.fields.iter().filter_map(|field| {
            let value = item["fields"].get(&field.id)?;
            let option = field
                .options
                .iter()
                .find(|o| Some(o.id.as_str()) == value.as_str());
            let shown = option.map_or_else(|| value.clone(), |o| o.name.clone().into());
            Some((field.name.clone(), shown))
        });
        let some = |name: &str| item[name].as_i64().filter(|count| *count > 0);
        json!({
            "key": item["number"].as_i64().map(|n| self.key(n)),
            "type": item["type"],
            "title": item["title"],
            "state": self.state_name(&item["state"]),
            "priority": Priority::name(&item["priority"]),
            "points": item["points"],
            "assignee": self.person_name(&item["assignee_id"]),
            "sprint": sprint.map(|s| s.name.as_str()),
            "parent": item["parent"].as_i64().map(|n| self.key(n)),
            "tags": item["tags"],
            "fields": own.collect::<Map<_, _>>(),
            "items_under_it": some("child_count"),
            "files": some("attachment_count"),
            "updated": item["updated_at"],
        })
    }
}

fn unknown<'a>(what: &str, name: &str, known: impl Iterator<Item = &'a str>) -> Trouble {
    let known: Vec<&str> = known.take(50).collect();
    Trouble(match known.is_empty() {
        true => format!("There is no {what} called {name}. There are none in this project."),
        false => format!(
            "There is no {what} called {name}. There is: {}.",
            known.join(", ")
        ),
    })
}
