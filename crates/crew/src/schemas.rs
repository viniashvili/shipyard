//! JSON Schemas passed to `claude --json-schema`. These make handoffs machine-checkable.

use serde_json::{Value, json};

pub fn criteria() -> Value {
    json!({
        "type": "object",
        "properties": {
            "acceptanceCriteria": {
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "AC-1, AC-2, …" },
                        "text": { "type": "string", "description": "Observable, testable statement" },
                        "check": {
                            "type": "string",
                            "enum": ["code", "service", "ui"],
                            "description": "How a tester proves it: code = unit tests, a command or reading code; service = needs the app/server running (HTTP requests, CLI against a live server); ui = needs a browser (pages, layout, styles, clicks)"
                        }
                    },
                    "required": ["id", "text", "check"]
                }
            },
            "summary": { "type": "string" }
        },
        "required": ["acceptanceCriteria"]
    })
}

pub fn follow_up_criteria() -> Value {
    json!({
        "type": "object",
        "properties": {
            "acceptanceCriteria": {
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "ignored; ids are assigned by the orchestrator" },
                        "text": { "type": "string", "description": "Observable, testable statement" },
                        "check": {
                            "type": "string",
                            "enum": ["code", "service", "ui"],
                            "description": "How a tester proves it: code = unit tests, a command or reading code; service = needs the app/server running (HTTP requests, CLI against a live server); ui = needs a browser (pages, layout, styles, clicks)"
                        }
                    },
                    "required": ["text", "check"]
                }
            },
            "large": { "type": "boolean", "description": "true only if the change needs several independent parallel tasks" },
            "superseded": {
                "type": "array",
                "description": "Existing criteria this follow-up overrides (they contradict what the user now asks). Not for criteria that merely need re-checking.",
                "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "an existing criterion id, e.g. AC-1" },
                        "reason": { "type": "string", "description": "what in the follow-up replaces it" }
                    },
                    "required": ["id", "reason"]
                }
            },
            "summary": { "type": "string" }
        },
        "required": ["acceptanceCriteria", "large"]
    })
}

pub fn tasks(agent_names: &[String]) -> Value {
    json!({
        "type": "object",
        "properties": {
            "tasks": {
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "short kebab-case id, unique" },
                        "title": { "type": "string" },
                        "description": { "type": "string", "description": "self-contained instructions incl. file ownership and tests" },
                        "agent": { "type": "string", "enum": agent_names },
                        "dependsOn": { "type": "array", "items": { "type": "string" } },
                        "covers": { "type": "array", "items": { "type": "string" }, "description": "acceptance criterion ids" }
                    },
                    "required": ["id", "title", "description", "agent", "dependsOn", "covers"]
                }
            },
            "summary": { "type": "string" }
        },
        "required": ["tasks"]
    })
}

pub fn verdict() -> Value {
    json!({
        "type": "object",
        "properties": {
            "criteria": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "status": {
                            "type": "string",
                            "enum": ["pass", "fail", "needs_review"],
                            "description": "pass/fail only with evidence you produced; needs_review when you cannot verify it automatically or the criterion itself is wrong"
                        },
                        "evidence": { "type": "string", "description": "pass/fail: command run + relevant output, or test name. needs_review: exactly what a human should check, or why the criterion is wrong" },
                        "reason": {
                            "type": "string",
                            "enum": ["not_run", "needs_human", "criterion_wrong"],
                            "description": "Only for needs_review: not_run = you didn't manage to run the check here; needs_human = it needs a device, credentials, a paid service or human taste; criterion_wrong = the criterion itself is wrong"
                        }
                    },
                    "required": ["id", "status", "evidence"]
                }
            },
            "summary": { "type": "string" }
        },
        "required": ["criteria", "summary"]
    })
}

pub fn triage(workflows: &[String], optional_stages: &[String]) -> Value {
    let skip_items = if optional_stages.is_empty() { json!({ "type": "string" }) } else { json!({ "type": "string", "enum": optional_stages }) };
    json!({
        "type": "object",
        "properties": {
            "workflow": { "type": "string", "enum": workflows },
            "skipStages": { "type": "array", "items": skip_items },
            "reasoning": { "type": "string" }
        },
        "required": ["workflow", "skipStages", "reasoning"]
    })
}

/// Reading a follow-up: which unfinished stages to skip, whether it asks for new work, and (when `ask_size`)
/// whether that work is small or needs the full workflow.
pub fn follow_up_route(unfinished: &[String], ask_size: bool) -> Value {
    let skip_items = if unfinished.is_empty() { json!({ "type": "string", "enum": [""] }) } else { json!({ "type": "string", "enum": unfinished }) };
    let mut props = json!({
        "skipStages": { "type": "array", "items": skip_items, "maxItems": unfinished.len() },
        "newWork": { "type": "boolean" },
        "reasoning": { "type": "string" }
    });
    let mut required = vec!["skipStages", "newWork", "reasoning"];
    if ask_size {
        props["size"] = json!({ "type": "string", "enum": ["small", "full"] });
        required.push("size");
    }
    json!({ "type": "object", "properties": props, "required": required })
}
