//! The skills in `.claude/skills`, served as MCP prompts: how to do each job with the tools, for
//! any harness and from an installed Koharu. The skill files are the only source.

use rmcp::model::{GetPromptResult, Prompt, PromptMessage, Role};

struct Skill {
    name: &'static str,
    file: &'static str,
    /// What the skill refers to, which a harness with only the prompt doesn't have: each with its
    /// heading.
    with: &'static [(&'static str, &'static str)],
}

const CHECK_OCR: &str = include_str!("../../../../../.claude/skills/check-ocr/SKILL.md");
const OCR_ENGLISH: &str =
    include_str!("../../../../../.claude/skills/new-series/scripts/ocr_english.ps1");

const SKILLS: &[Skill] = &[
    Skill {
        name: "new-series",
        file: include_str!("../../../../../.claude/skills/new-series/SKILL.md"),
        with: &[
            ("check-ocr", CHECK_OCR),
            ("scripts/ocr_english.ps1, to save as a file", OCR_ENGLISH),
        ],
    },
    Skill {
        name: "prep-chapter",
        file: include_str!("../../../../../.claude/skills/prep-chapter/SKILL.md"),
        with: &[("check-ocr", CHECK_OCR)],
    },
    Skill {
        name: "check-ocr",
        file: CHECK_OCR,
        with: &[],
    },
    Skill {
        name: "check-translation",
        file: include_str!("../../../../../.claude/skills/check-translation/SKILL.md"),
        with: &[],
    },
    Skill {
        name: "check-lettering",
        file: include_str!("../../../../../.claude/skills/check-lettering/SKILL.md"),
        with: &[],
    },
];

/// A skill file's description, from its front matter, and the instructions under it.
fn parts(file: &str) -> (String, String) {
    let file = file.replace("\r\n", "\n");
    let Some((front, body)) = file
        .strip_prefix("---\n")
        .and_then(|file| file.split_once("\n---\n"))
    else {
        return (String::new(), file);
    };
    let description = front
        .lines()
        .find_map(|line| line.strip_prefix("description: "))
        .unwrap_or_default();
    (description.to_owned(), body.trim().to_owned())
}

pub(super) fn list() -> Vec<Prompt> {
    SKILLS
        .iter()
        .map(|skill| Prompt::new(skill.name, Some(parts(skill.file).0), None))
        .collect()
}

pub(super) fn get(name: &str) -> Option<GetPromptResult> {
    let skill = SKILLS.iter().find(|skill| skill.name == name)?;
    let (description, mut text) = parts(skill.file);
    for (heading, file) in skill.with {
        let (_, file) = parts(file);
        text.push_str(&format!("\n\n---\n\n# For reference: {heading}\n\n{file}"));
    }
    Some(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)])
            .with_description(description),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{SKILLS, get, list, parts};
    use crate::commands::mcp::{INSTRUCTIONS, definitions};

    #[test]
    fn every_skill_is_served_with_its_description() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.claude/skills");
        let files: BTreeSet<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        let served: BTreeSet<_> = list().into_iter().map(|prompt| prompt.name).collect();
        assert_eq!(served, files);
        for skill in SKILLS {
            assert!(skill.file.contains(&format!("name: {}", skill.name)));
            assert!(INSTRUCTIONS.contains(skill.name), "{}", skill.name);
            let (description, body) = parts(skill.file);
            assert!(!description.is_empty() && body.starts_with("# "));
        }
        let prep = serde_json::to_string(&get("prep-chapter").unwrap()).unwrap();
        assert!(prep.contains("# Check a chapter's OCR"));
        assert!(get("no-such-skill").is_none());
    }

    /// A tool renamed or taken out can't leave its old name in a skill.
    #[test]
    fn skills_name_only_tools_there_are() {
        let tools: BTreeSet<_> = definitions().into_iter().map(|tool| tool.name).collect();
        let verbs = [
            "add_", "answer_", "apply_", "delete_", "find_", "flag_", "inspect_", "list_", "move_",
            "open_", "read_", "rename_", "run_", "set_", "settle_", "unload", "view_",
        ];
        for skill in SKILLS {
            for word in skill.file.split('`').skip(1).step_by(2) {
                let name = word.split([' ', '(']).next().unwrap_or_default();
                if verbs.iter().any(|verb| name.starts_with(verb)) {
                    assert!(tools.contains(name), "{} names {name}", skill.name);
                }
            }
        }
    }
}
