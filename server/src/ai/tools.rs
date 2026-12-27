//! The tools of the AI apps, in the way the assistant wants them: limited to one organisation, and
//! with words for the person who has to say yes.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{
    door::{Answer, Door},
    kit,
};
pub use crate::mcp::Effect;

pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub effect: Effect,
    input: fn() -> Value,
}

/// The field in which AI says what it is about to do.
pub const SAYS: &str = "in_words";

impl Tool {
    pub fn reads(&self) -> bool {
        self.effect == Effect::Reads
    }

    /// The schema of what it takes. What changes something also says in words what that is.
    pub fn schema(&self, ask: bool, _more: &[()]) -> Value {
        let mut schema = (self.input)();
        if ask && !self.reads() {
            if !schema["properties"].is_object() {
                schema["properties"] = json!({});
            }
            schema["properties"][SAYS] = json!({ "type": "string", "description": "What exactly this will do, in one short sentence for the person who has to say yes. With names, keys and dates." });
            match schema["required"].as_array_mut() {
                Some(needed) => needed.push(SAYS.into()),
                None => schema["required"] = json!([SAYS]),
            }
        }
        schema
    }

    pub async fn run(&self, door: &Door, org: &str, args: &Value) -> Answer<Value> {
        let mut args = args.clone();
        if let Some(args) = args.as_object_mut() {
            args.remove(SAYS);
        }
        let reply = crate::mcp::use_tool(&door.context.within(org), self.name, args).await?;
        let mut parts: Vec<Value> = reply.0.into_iter().map(read_part).collect();
        Ok(match parts.len() {
            1 => parts.remove(0),
            _ => Value::Array(parts),
        })
    }

    /// What a person sees of it before they say yes: exactly what is sent, with the titles of items
    /// beside their keys.
    pub fn lines(&self, args: &Value, names: &HashMap<String, String>) -> Vec<(String, String)> {
        let given = args.as_object().into_iter().flatten();
        given
            .filter(|(name, value)| *name != SAYS && !value.is_null())
            .map(|(name, value)| {
                let mut value = value.clone();
                put_names(&mut value, names);
                let value = match value {
                    Value::String(text) => text,
                    other => other.to_string(),
                };
                (name.replace('_', " "), value)
            })
            .collect()
    }
}

/// A part of an answer: figures as they are, and texts as texts.
fn read_part(part: Value) -> Value {
    match part["text"].as_str() {
        Some(text) => match serde_json::from_str::<Value>(text) {
            Ok(found @ (Value::Object(_) | Value::Array(_))) => found,
            _ => text.into(),
        },
        None => "This is a picture. It can't be looked at here.".into(),
    }
}

fn put_names(value: &mut Value, names: &HashMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(name) = names.get(text.as_str()) {
                *text = name.clone();
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|one| put_names(one, names)),
        Value::Object(map) => map.values_mut().for_each(|one| put_names(one, names)),
        _ => {}
    }
}

/// Collects the titles of items by their keys, such as "WEB-12".
pub fn learn_names(answer: &Value, names: &mut HashMap<String, String>) {
    match answer {
        Value::Object(map) => {
            let word = |map: &Map<String, Value>, name: &str| {
                map.get(name).and_then(Value::as_str).map(str::to_owned)
            };
            if let (Some(key), Some(title)) = (word(map, "key"), word(map, "title")) {
                names.insert(key.clone(), format!("{key}: {title}"));
            }
            map.values().for_each(|one| learn_names(one, names));
        }
        Value::Array(list) => list.iter().for_each(|one| learn_names(one, names)),
        _ => {}
    }
}

/// Everything the assistant can use.
pub fn all() -> Vec<Tool> {
    let tools = crate::mcp::all_tools().into_iter();
    tools
        .filter(|tool| !kit::NOT_HERE.contains(&tool.name))
        .map(|tool| Tool {
            name: tool.name,
            title: tool.title,
            about: tool.about,
            effect: tool.effect,
            input: tool.input,
        })
        .collect()
}

pub fn find(name: &str) -> Option<Tool> {
    all().into_iter().find(|tool| tool.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_changes_something_says_so() {
        for tool in all() {
            let schema = tool.schema(true, &[]);
            assert_eq!(schema["type"], "object", "{}", tool.name);
            let says = schema["properties"][SAYS].is_object();
            assert_eq!(says, !tool.reads(), "{}", tool.name);
        }
        for name in kit::NOT_HERE {
            assert!(find(name).is_none(), "{name}");
            let there = crate::mcp::all_tools()
                .iter()
                .any(|tool| tool.name == *name);
            assert!(there, "{name} is not a tool any more");
        }
    }

    #[test]
    fn people_see_titles_beside_keys() {
        let mut names = HashMap::new();
        let found = json!({ "items": [{ "key": "WEB-3", "title": "Sign in fails" }] });
        learn_names(&found, &mut names);
        let tool = find("delete_item").unwrap();
        let lines = tool.lines(&json!({ "key": "WEB-3", SAYS: "Deletes it." }), &names);
        assert_eq!(lines, [("key".into(), "WEB-3: Sign in fails".into())]);
    }
}
