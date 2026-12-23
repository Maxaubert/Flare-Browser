//! The app's own questions to a page, asked over CDP `Runtime.evaluate`: `ExecuteScript` gives the page a user gesture,
//! which lets it open windows as if the person had clicked.

use serde_json::{Value, json};

/// The parameters of `Runtime.evaluate` for `js`.
pub fn evaluate_params(js: &str) -> String {
    json!({
        "expression": js,
        "returnByValue": true,
        "userGesture": false,
        "silent": true,
    })
    .to_string()
}

/// The value in the answer of `Runtime.evaluate`, as `ExecuteScript` would give it: JSON, and `null` for a script
/// that threw or has no value.
pub fn evaluated(answer: &str) -> String {
    let v: Value = serde_json::from_str(answer).unwrap_or(Value::Null);
    if v.get("exceptionDetails").is_some() {
        return "null".to_string();
    }
    v["result"]["value"].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_no_click_and_answers_as_execute_script_does() {
        let p: Value = serde_json::from_str(&evaluate_params("a \"b\"\n1")).unwrap();
        assert_eq!(p["userGesture"], false);
        assert_eq!(p["expression"], "a \"b\"\n1");
        let ok = r#"{"result":{"type":"object","value":{"x":1,"t":"å"}}}"#;
        assert_eq!(evaluated(ok), r#"{"x":1,"t":"å"}"#);
        assert_eq!(
            evaluated(r#"{"result":{"type":"boolean","value":true}}"#),
            "true"
        );
        assert_eq!(evaluated(r#"{"result":{"type":"undefined"}}"#), "null");
        let threw =
            r#"{"result":{"type":"object","value":{}},"exceptionDetails":{"text":"Uncaught"}}"#;
        assert_eq!(evaluated(threw), "null");
        assert_eq!(evaluated("no json"), "null");
    }
}
