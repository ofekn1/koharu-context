//! Short IDs for agents. A page's or block's ID is 36 characters, a fifth of everything
//! read_chapter answered with, so an agent is given its last eight and any tool takes them back.
//! They come from the ID's end since its start is the time it was made: blocks of one run start
//! alike, and the last 32 bits are random. The full ID works too, for an agent that has one.
//!
//! Both ways are done at the server's edge, on a call's arguments and on its answer's text, so no
//! tool knows of them, upstream's among them.

use anyhow::{Context as _, Result, bail};
use koharu_scene::Snapshot;
use serde_json::Value;

/// A page can be given by its label or its number too: a chapter that isn't open has shown the
/// agent no IDs yet, only how many pages it has.
const FULL: usize = 36;
const SHORT: usize = 8;

/// The argument names that hold page and block IDs, in every tool.
const ARGUMENTS: [&str; 5] = ["page", "pages", "element", "elements", "parent"];

fn is_page(name: &str) -> bool {
    matches!(name, "page" | "pages")
}

/// `text` with every full ID in it cut to its short one: an answer, or an error that names a block.
pub(super) fn shorten(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut kept = 0;
    let mut at = 0;
    while at + FULL <= bytes.len() {
        if is_full(&bytes[at..at + FULL])
            && !at
                .checked_sub(1)
                .is_some_and(|before| part_of_id(bytes[before]))
            && !bytes.get(at + FULL).is_some_and(|after| part_of_id(*after))
        {
            out.push_str(&text[kept..at]);
            kept = at + FULL - SHORT;
            at += FULL;
        } else {
            at += 1;
        }
    }
    out.push_str(&text[kept..]);
    out
}

fn part_of_id(byte: u8) -> bool {
    byte.is_ascii_hexdigit() || byte == b'-'
}

/// 8-4-4-4-12 hexadecimal digits. All ASCII, so a match always starts and ends between characters.
fn is_full(bytes: &[u8]) -> bool {
    bytes.len() == FULL
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn is_short(value: &str) -> bool {
    value.len() == SHORT && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Puts the full ID in place of each short one, or page's label or number, in a call's arguments.
/// Without a chapter to find them in, a call that gives any is refused.
pub(super) fn expand(arguments: &mut Value, snapshot: Option<&Snapshot>) -> Result<()> {
    each(arguments, &mut |name, value| {
        let snapshot = snapshot.context("no chapter is open: call open_chapter first")?;
        if is_full(value.as_bytes()) {
            return Ok(());
        }
        let page = is_page(name)
            .then(|| {
                let pages = snapshot
                    .pages()
                    .map(|page| Ok((page.id().to_string(), page.page()?.label)))
                    .collect::<Result<Vec<_>>>()?;
                named_page(value, &pages)
            })
            .transpose()?
            .flatten();
        *value = match page {
            Some(page) => page,
            None => resolve(
                value,
                snapshot.entities().map(|entity| entity.id().to_string()),
            )?,
        };
        Ok(())
    })
}

/// The ID of the page `given` names by its label, or else by its number in the chapter, from 1.
/// None when it may be a short ID.
fn named_page(given: &str, pages: &[(String, String)]) -> Result<Option<String>> {
    let mut labelled = pages.iter().filter(|(_, label)| label == given);
    if let Some((id, _)) = labelled.next() {
        if labelled.next().is_some() {
            bail!("more than one page is labelled {given}: give its ID or its number");
        }
        return Ok(Some(id.clone()));
    }
    if is_short(given) {
        return Ok(None);
    }
    let number = given.parse::<usize>().ok();
    match number.and_then(|number| pages.get(number.checked_sub(1)?)) {
        Some((id, _)) => Ok(Some(id.clone())),
        None => bail!(
            "the chapter has no page {given}: give its ID, its label or its number, 1 to {}",
            pages.len()
        ),
    }
}

fn each(value: &mut Value, change: &mut impl FnMut(&str, &mut String) -> Result<()>) -> Result<()> {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                match value {
                    Value::String(id) if ARGUMENTS.contains(&name.as_str()) => change(name, id)?,
                    Value::Array(ids) if ARGUMENTS.contains(&name.as_str()) => {
                        for id in ids {
                            if let Value::String(id) = id {
                                change(name, id)?;
                            }
                        }
                    }
                    value => each(value, change)?,
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                each(item, change)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn resolve(short: &str, ids: impl Iterator<Item = String>) -> Result<String> {
    let wanted = short.to_ascii_lowercase();
    let mut found = ids.filter(|id| is_short(short) && id.ends_with(&wanted));
    let Some(id) = found.next() else {
        bail!(
            "the chapter has no page or block {short}: read_chapter gives the IDs as they are now"
        );
    };
    if found.next().is_some() {
        bail!("{short} fits more than one page or block of the chapter");
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ONE: &str = "01a2478e-5db5-7a32-bf1c-cb915d2c635a";
    const TWO: &str = "01a2478e-5db5-7a32-bf1c-cbae3add5089";

    #[test]
    fn an_answers_ids_are_cut_and_its_text_is_kept() {
        assert_eq!(
            shorten(&format!(r#"[{{"id":"{ONE}","japanese":"塔だ"}},"{TWO}"]"#)),
            r#"[{"id":"5d2c635a","japanese":"塔だ"},"3add5089"]"#
        );
        assert_eq!(shorten(&format!("no block {TWO}")), "no block 3add5089");
        // Longer runs of digits aren't IDs.
        let longer = format!("{ONE}0");
        assert_eq!(shorten(&longer), longer);
        assert_eq!(shorten("塔"), "塔");
    }

    #[test]
    fn only_arguments_that_hold_ids_are_changed() {
        let mut arguments = json!({
            "page": "5d2c635a",
            "edits": [{ "element": ONE, "text": "5d2c635a" }],
            "elements": ["3add5089"],
        });
        each(&mut arguments, &mut |_, value| {
            if is_short(value) {
                *value = resolve(value, [ONE, TWO].into_iter().map(str::to_owned))?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(
            arguments,
            json!({
                "page": ONE,
                "edits": [{ "element": ONE, "text": "5d2c635a" }],
                "elements": [TWO],
            })
        );
    }

    #[test]
    fn an_unknown_or_shared_ending_is_refused() {
        let ids = || [ONE, TWO, ONE].into_iter().map(str::to_owned);
        assert!(resolve("00000000", ids()).is_err());
        assert!(resolve("5d2c635a", ids()).is_err());
        assert_eq!(resolve("3ADD5089", ids()).unwrap(), TWO);
    }

    #[test]
    fn a_page_is_named_by_its_label_or_its_number() {
        let pages = [ONE, TWO].map(str::to_owned).into_iter();
        let pages = pages
            .zip(["002.jpg", "010.jpg"].map(str::to_owned))
            .collect::<Vec<_>>();
        let named = |given| named_page(given, &pages);
        assert_eq!(named("010.jpg").unwrap().as_deref(), Some(TWO));
        assert_eq!(named("2").unwrap().as_deref(), Some(TWO));
        assert_eq!(named("5d2c635a").unwrap(), None);
        for missing in ["0", "3", "003.jpg", ""] {
            assert!(named(missing).is_err(), "{missing}");
        }
        let twice = [(ONE, "001"), (TWO, "001")].map(|(id, label)| (id.into(), label.into()));
        assert!(named_page("001", &twice).is_err());
    }

    /// Through `expand` itself on a chapter: its parts can each be right and the call still not be.
    #[tokio::test]
    async fn a_calls_short_ids_page_labels_and_page_numbers_become_full_ids() {
        use koharu_scene::{At, Cause, PageDraft, Session, Step};

        let mut session = Session::memory().await.unwrap();
        let patch = session
            .snapshot()
            .patch(|edit| {
                for label in ["001.jpg", "002.jpg"] {
                    let page = edit.add_page(PageDraft::new(label, 800.0, 1200.0), At::End)?;
                    edit.add_text_content(page, At::End)?;
                }
                Ok(())
            })
            .unwrap();
        session
            .commit(patch, &Cause::user("Add pages"), Step::Own)
            .await
            .unwrap();
        let snapshot = session.snapshot();
        let pages = snapshot
            .pages()
            .map(|page| page.id().to_string())
            .collect::<Vec<_>>();
        let block = snapshot
            .entities()
            .map(|entity| entity.id().to_string())
            .find(|id| !pages.contains(id))
            .unwrap();
        let short = |id: &str| id[FULL - SHORT..].to_owned();

        let mut given = json!({
            "pages": ["1", "002.jpg", short(&pages[0]), pages[1]],
            "page": "2",
            "element": short(&block),
        });
        expand(&mut given, Some(&snapshot)).unwrap();
        assert_eq!(
            given,
            json!({
                "pages": [pages[0], pages[1], pages[0], pages[1]],
                "page": pages[1],
                "element": block,
            })
        );
        for wrong in [
            json!({ "page": "3" }),
            json!({ "element": "1" }),
            json!({ "element": "00000000" }),
        ] {
            assert!(
                expand(&mut wrong.clone(), Some(&snapshot)).is_err(),
                "{wrong}"
            );
        }
        assert!(expand(&mut json!({ "page": "1" }), None).is_err());
        assert!(expand(&mut json!({ "search": "1" }), None).is_ok());
    }
}
