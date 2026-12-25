//! Saved queries: conditions on items, turned into MongoDB filters.

use chrono::NaiveDate;
use mongodb::bson::{Bson, Document, doc, oid::ObjectId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    error::{ApiResult, bad},
    models::{FieldKind, Project},
};

const MAX_CONDITIONS: usize = 20;
const MAX_VALUES: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Match {
    #[default]
    All,
    Any,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    /// Equal to any of the values.
    Is,
    IsNot,
    Contains,
    NotContains,
    /// At least, or on or after.
    Min,
    /// At most, or on or before.
    Max,
    /// Within a number of days: the past ones for when an item was created or updated, the
    /// coming ones for a project's own dates.
    Within,
    Empty,
    NotEmpty,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Condition {
    /// Such as "state", or "field:" and the id of one of the project's own fields.
    pub field: String,
    pub test: Test,
    #[serde(default)]
    pub values: Vec<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sort {
    pub field: String,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Definition {
    #[serde(default, rename = "match")]
    pub matching: Match,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    pub sort: Option<Sort>,
}

/// What "me", "today" and "the current sprint" stand for when a query runs.
pub struct Now {
    pub user_id: ObjectId,
    pub today: NaiveDate,
    /// Time zone that decides when a day begins.
    pub zone: String,
    pub current_sprints: Vec<ObjectId>,
}

/// How a field is stored, which decides what can be asked about it.
enum Column {
    Text(String),
    Number(String),
    /// One id or word out of several.
    Choice(String),
    /// Ids that are stored as object ids. The flag tells people from sprints.
    Person(String),
    Sprint(String),
    Tags(String),
    /// A calendar day, stored as text.
    Day(String),
    /// A moment in time.
    Moment(String),
}

impl Column {
    fn find(project: &Project, field: &str) -> ApiResult<Self> {
        let path = field.to_owned();
        Ok(match field {
            "title" => Self::Text(path),
            "points" | "priority" | "number" | "parent" => Self::Number(path),
            "state" | "type" | "category" => Self::Choice(path),
            "assignee" => Self::Person("assignee_id".into()),
            "sprint" => Self::Sprint("sprint_id".into()),
            "tags" => Self::Tags(path),
            "created" => Self::Moment("created_at".into()),
            "updated" => Self::Moment("updated_at".into()),
            _ => {
                let own = field.strip_prefix("field:").unwrap_or_default();
                let own = project.fields.iter().find(|f| f.id == own);
                let own = own.ok_or_else(|| bad("The query uses a field that does not exist."))?;
                let path = format!("fields.{}", own.id);
                match own.kind {
                    FieldKind::Text => Self::Text(path),
                    FieldKind::Number => Self::Number(path),
                    FieldKind::Date => Self::Day(path),
                    FieldKind::Choice => Self::Choice(path),
                }
            }
        })
    }

    fn path(&self) -> &str {
        match self {
            Self::Text(p) | Self::Number(p) | Self::Choice(p) | Self::Person(p) => p,
            Self::Sprint(p) | Self::Tags(p) | Self::Day(p) | Self::Moment(p) => p,
        }
    }
}

impl Definition {
    pub fn check(&self, project: &Project, now: &Now) -> ApiResult<()> {
        self.filter(project, now)?;
        self.sort_path(project).map(drop)
    }

    /// Items of the project that fit the conditions. The project is always part of the
    /// filter, whatever the conditions say.
    pub fn filter(&self, project: &Project, now: &Now) -> ApiResult<Document> {
        if self.conditions.len() > MAX_CONDITIONS {
            return Err(bad(format!(
                "A query can have at most {MAX_CONDITIONS} conditions."
            )));
        }
        let mut filter = doc! { "project_id": project.id };
        if !self.conditions.is_empty() {
            let conditions: Vec<Document> = self
                .conditions
                .iter()
                .map(|c| condition(c, project, now))
                .collect::<ApiResult<_>>()?;
            let word = if self.matching == Match::All {
                "$and"
            } else {
                "$or"
            };
            filter.insert(word, conditions);
        }
        Ok(filter)
    }

    /// Where to sort by, and which way.
    pub fn sort_path(&self, project: &Project) -> ApiResult<(String, i32)> {
        let Some(sort) = &self.sort else {
            return Ok(("rank".into(), 1));
        };
        let direction = if sort.descending { -1 } else { 1 };
        if sort.field == "rank" {
            return Ok(("rank".into(), direction));
        }
        match Column::find(project, &sort.field)? {
            Column::Text(p) | Column::Number(p) | Column::Day(p) | Column::Moment(p) => {
                Ok((p, direction))
            }
            _ => Err(bad("Items can't be sorted by that field.")),
        }
    }
}

/// The order for a list that is sorted by one value. Items with the same one go by number.
pub fn order(path: &str, direction: i32) -> Document {
    let mut order = doc! { path: direction };
    if path != "number" {
        order.insert("number", 1);
    }
    order
}

fn text(value: &Value) -> ApiResult<&str> {
    value
        .as_str()
        .filter(|t| t.len() <= 500)
        .ok_or_else(|| bad("A condition needs a text."))
}

fn number(value: &Value) -> ApiResult<f64> {
    value
        .as_f64()
        .ok_or_else(|| bad("A condition needs a number."))
}

fn day(value: &Value, now: &Now) -> ApiResult<NaiveDate> {
    match value.as_str() {
        Some("@today") => Ok(now.today),
        Some(day) => day.parse().map_err(|_| bad("A condition needs a date.")),
        None => Err(bad("A condition needs a date.")),
    }
}

fn condition(c: &Condition, project: &Project, now: &Now) -> ApiResult<Document> {
    let column = Column::find(project, &c.field)?;
    let path = column.path().to_owned();
    if c.values.len() > MAX_VALUES {
        return Err(bad(format!(
            "A condition can have at most {MAX_VALUES} values."
        )));
    }
    // A missing field and an empty one are the same thing, and `null` matches both.
    match (c.test, &column) {
        (Test::Empty, Column::Tags(_)) => return Ok(doc! { path: { "$size": 0 } }),
        (Test::NotEmpty, Column::Tags(_)) => {
            return Ok(doc! { path: { "$not": { "$size": 0 } } });
        }
        (Test::Empty, _) => return Ok(doc! { path: null }),
        (Test::NotEmpty, _) => return Ok(doc! { path: { "$ne": null } }),
        _ => {}
    }
    let first = c
        .values
        .first()
        .ok_or_else(|| bad("A condition has no value yet."))?;
    let among = |values: Vec<Bson>| match c.test {
        Test::Is => Ok(doc! { &path: { "$in": values } }),
        Test::IsNot => Ok(doc! { &path: { "$nin": values } }),
        _ => Err(bad("That comparison does not work for this field.")),
    };
    let unsupported = || bad("That comparison does not work for this field.");

    match column {
        Column::Text(_) => {
            let pattern = crate::routes::escape_regex(text(first)?);
            let like = |pattern: String| doc! { "$regex": pattern, "$options": "i" };
            Ok(match c.test {
                Test::Contains => doc! { path: like(pattern) },
                Test::NotContains => doc! { path: { "$not": like(pattern) } },
                Test::Is => doc! { path: like(format!("^{pattern}$")) },
                Test::IsNot => doc! { path: { "$not": like(format!("^{pattern}$")) } },
                _ => return Err(unsupported()),
            })
        }
        Column::Number(_) => match c.test {
            Test::Min => Ok(doc! { path: { "$gte": number(first)? } }),
            Test::Max => Ok(doc! { path: { "$lte": number(first)? } }),
            _ => {
                let values = c.values.iter().map(|v| number(v).map(Bson::Double));
                among(values.collect::<ApiResult<_>>()?)
            }
        },
        Column::Choice(_) => {
            let values = c.values.iter().map(|v| match v {
                Value::Null => Ok(Bson::Null),
                other => text(other).map(Bson::from),
            });
            among(values.collect::<ApiResult<_>>()?)
        }
        Column::Tags(_) => {
            let values = c
                .values
                .iter()
                .map(|v| Ok(Bson::from(text(v)?.to_lowercase())));
            among(values.collect::<ApiResult<_>>()?)
        }
        Column::Person(_) => {
            let values = c.values.iter().map(|v| match v.as_str() {
                Some("@me") => Ok(Bson::ObjectId(now.user_id)),
                Some(id) => id
                    .parse()
                    .map(Bson::ObjectId)
                    .map_err(|_| bad("Unknown person.")),
                None => Ok(Bson::Null),
            });
            among(values.collect::<ApiResult<_>>()?)
        }
        Column::Sprint(_) => {
            let mut values = Vec::new();
            for value in &c.values {
                match value.as_str() {
                    Some("@current") => {
                        values.extend(now.current_sprints.iter().copied().map(Bson::ObjectId));
                    }
                    Some(id) => {
                        let id = id.parse().map_err(|_| bad("Unknown sprint."))?;
                        values.push(Bson::ObjectId(id));
                    }
                    None => values.push(Bson::Null),
                }
            }
            among(values)
        }
        Column::Day(_) => {
            let show = |day: NaiveDate| day.format("%Y-%m-%d").to_string();
            Ok(match c.test {
                Test::Is => doc! { path: show(day(first, now)?) },
                Test::IsNot => doc! { path: { "$ne": show(day(first, now)?) } },
                Test::Min => doc! { path: { "$gte": show(day(first, now)?) } },
                Test::Max => doc! { path: { "$lte": show(day(first, now)?) } },
                Test::Within => {
                    let last = now.today + days(first)?;
                    doc! { path: { "$gte": show(now.today), "$lte": show(last) } }
                }
                _ => return Err(unsupported()),
            })
        }
        Column::Moment(_) => {
            // Leaves it to MongoDB, which knows time zones, to say when a day begins.
            let begins = |day: NaiveDate| {
                doc! { "$dateFromString": {
                    "dateString": day.format("%Y-%m-%dT00:00:00").to_string(),
                    "timezone": &now.zone,
                } }
            };
            let next = |day: NaiveDate| day + chrono::Duration::days(1);
            let value = format!("${path}");
            let since = |day| doc! { "$gte": [&value, begins(day)] };
            let before = |day| doc! { "$lt": [&value, begins(day)] };
            let test = match c.test {
                Test::Min => since(day(first, now)?),
                Test::Max => before(next(day(first, now)?)),
                Test::Is => {
                    let day = day(first, now)?;
                    doc! { "$and": [since(day), before(next(day))] }
                }
                Test::Within => since(now.today - days(first)?),
                _ => return Err(unsupported()),
            };
            Ok(doc! { "$expr": test })
        }
    }
}

fn days(value: &Value) -> ApiResult<chrono::Duration> {
    let days = value.as_i64().filter(|days| (0..=3650).contains(days));
    Ok(chrono::Duration::days(
        days.ok_or_else(|| bad("Give a number of days up to 3650."))?,
    ))
}
