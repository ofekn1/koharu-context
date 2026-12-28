//! The Chapters group's font tools: the fonts Koharu letters with, the series' font per tag, and
//! the open chapter lettered in them. They save and apply as the series' Fonts tab and the Type
//! section's *Apply the series' fonts* do ([`cfmt::font`]).

use anyhow::{Context as _, Result, bail, ensure};
use cfmt::{font::TagFont, tags::BlockType};
use koharu_agent::Invocation;
use koharu_desktop::Desktop;
use koharu_scene::{Cause, FontStyle};
use rmcp::model::JsonObject;
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;

use super::{Definition, Group, Kind, editing::parse};
use crate::commands::{
    ChannelExt as _, canvas::CanvasChannel, chapter, fonts::FontFamily, lifecycle::SeriesChannel,
    project::CurrentProject, series,
};

pub(super) fn definitions() -> Vec<Definition> {
    vec![
        definition::<ListFonts>(
            "list_fonts",
            Kind::Read,
            "The fonts Koharu can letter with, by the names set_series_fonts takes. With search, \
             the matches with their styles and weights; without, every name.",
        ),
        definition::<SetSeriesFonts>(
            "set_series_fonts",
            Kind::Series,
            "Set a series' font for each kind of text, saved at once. A kind left out keeps its \
             font, and an empty font clears it: a kind with none letters in dialogue's. No \
             chapter changes until apply_series_fonts. Answers with the series' fonts as saved.",
        ),
        definition::<ApplySeriesFonts>(
            "apply_series_fonts",
            Kind::Change,
            "Letter the open chapter in its series' fonts, as one undo step. Blocks whose font \
             was set by hand keep it unless hand_set_too. Answers with how many blocks changed \
             font and how many kept their own.",
        ),
    ]
}

fn definition<T: JsonSchema>(name: &'static str, kind: Kind, description: &str) -> Definition {
    Definition {
        name,
        group: Group::Chapters,
        kind,
        description: description.to_owned(),
        schema: serde_json::to_value(schema_for!(T)).expect("schema serializes"),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListFonts {
    /// Part of a name, or a kind: comic, dialogue, sound-effect, handwritten, serif, sans-serif.
    /// Fonts installed on the PC often have no kind.
    search: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetSeriesFonts {
    /// The series' ID, from list_series.
    series: String,
    fonts: Vec<SetFont>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetFont {
    text: LetteredType,
    /// A name from list_fonts, or empty to clear.
    font: String,
    /// Regular when left out.
    weight: Option<u16>,
    #[serde(default)]
    italic: bool,
}

/// The block types that are lettered, as the schema shows them.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum LetteredType {
    Dialogue,
    Thought,
    Narration,
    Sfx,
    Background,
    Offpanel,
}

impl From<LetteredType> for BlockType {
    fn from(lettered: LetteredType) -> Self {
        match lettered {
            LetteredType::Dialogue => Self::Dialogue,
            LetteredType::Thought => Self::Thought,
            LetteredType::Narration => Self::Narration,
            LetteredType::Sfx => Self::Sfx,
            LetteredType::Background => Self::Background,
            LetteredType::Offpanel => Self::Offpanel,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApplySeriesFonts {
    /// Also the blocks whose font was set by hand: only when the user asked.
    #[serde(default)]
    hand_set_too: bool,
}

pub(super) async fn call(
    handle: &AppHandle<CefRuntime>,
    name: &str,
    arguments: JsonObject,
    cause: &Cause,
) -> Result<Invocation> {
    match name {
        "list_fonts" => {
            let ListFonts { search } = parse(arguments)?;
            let families = families(handle).await?;
            let search = search.unwrap_or_default().trim().to_lowercase();
            Invocation::read(if search.is_empty() {
                json!({ "fonts": families.iter().map(|family| &family.name).collect::<Vec<_>>() })
            } else {
                json!({ "fonts": found(&families, &search) })
            })
        }
        "set_series_fonts" => set_series_fonts(handle, parse(arguments)?).await,
        "apply_series_fonts" => {
            let ApplySeriesFonts { hand_set_too } = parse(arguments)?;
            let applied = chapter::letter_in_series_fonts(
                &handle.state::<Desktop>(),
                &handle.state::<CurrentProject>(),
                &handle.state::<CanvasChannel>(),
                hand_set_too,
                cause,
            )
            .await?;
            Invocation::changed(json!({
                "changed": applied.changes,
                "kept_own_font": applied.kept,
            }))
        }
        _ => bail!("Koharu has no tool {name}"),
    }
}

async fn families(handle: &AppHandle<CefRuntime>) -> Result<Vec<FontFamily>> {
    Ok(handle
        .state::<Desktop>()
        .renderer()
        .available_fonts()
        .await?
        .into_iter()
        .map(FontFamily::from)
        .collect())
}

/// The families with `search` in their name or as their kind, each with its faces: "400, 700,
/// 400 italic".
fn found(families: &[FontFamily], search: &str) -> Map<String, Value> {
    families
        .iter()
        .filter(|family| {
            family.name.to_lowercase().contains(search)
                || family
                    .metadata
                    .classifications
                    .iter()
                    .any(|kind| kind == search)
        })
        .map(|family| (family.name.clone(), Value::String(faces(family))))
        .collect()
}

fn faces(family: &FontFamily) -> String {
    let mut faces = Vec::new();
    for face in &family.faces {
        let weight = face.weight_range.map_or_else(
            || face.weight.to_string(),
            |range| format!("{}-{}", range.minimum, range.maximum),
        );
        let face = if face.style == FontStyle::Normal {
            weight
        } else {
            format!("{weight} italic")
        };
        if !faces.contains(&face) {
            faces.push(face);
        }
    }
    faces.join(", ")
}

/// The font as the series keeps it, refused when the PC and the catalog have no such face: the
/// renderer would letter in another without a word.
fn pick(families: &[FontFamily], given: &SetFont) -> Result<Option<TagFont>> {
    let name = given.font.trim();
    if name.is_empty() {
        return Ok(None);
    }
    let family = families
        .iter()
        .find(|family| family.name.to_lowercase() == name.to_lowercase())
        .with_context(|| format!("Koharu has no font {name:?}: list_fonts gives the names"))?;
    // The family's own oblique is what the window offers where it has no italic.
    let style = if given.italic {
        [FontStyle::Italic, FontStyle::Oblique]
            .into_iter()
            .find(|style| family.faces.iter().any(|face| face.style == *style))
            .with_context(|| format!("{} has no italic: {}", family.name, faces(family)))?
    } else {
        FontStyle::Normal
    };
    if let Some(weight) = given.weight {
        ensure!(
            family.faces.iter().any(|face| face.style == style
                && face.weight_range.map_or(face.weight == weight, |range| {
                    (range.minimum..=range.maximum).contains(&weight)
                })),
            "{} has no such weight: {}",
            family.name,
            faces(family)
        );
    }
    Ok(Some(TagFont {
        font: family.name.clone(),
        weight: given.weight,
        style: given.italic.then_some(style),
    }))
}

async fn set_series_fonts(
    handle: &AppHandle<CefRuntime>,
    given: SetSeriesFonts,
) -> Result<Invocation> {
    ensure!(!given.fonts.is_empty(), "give at least one font");
    let families = families(handle).await?;
    let picked = given
        .fonts
        .iter()
        .map(|font| Ok((BlockType::from(font.text), pick(&families, font)?)))
        .collect::<Result<Vec<_>>>()?;
    let saved = series::library()?.update(&given.series, |saved| {
        for (tag, font) in picked {
            saved.fonts.set(tag, font)?;
        }
        Ok(())
    })?;
    handle
        .state::<SeriesChannel>()
        .channel
        .publish(given.series);
    Invocation::changed(json!({ "fonts": saved.fonts }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::fonts::{FontFace, FontMetadata, FontRange, FontSource};

    fn family(name: &str, kinds: &[&str], faces: &[(u16, FontStyle)]) -> FontFamily {
        FontFamily {
            name: name.to_owned(),
            metadata: FontMetadata {
                primary_script: None,
                scripts: Vec::new(),
                languages: Vec::new(),
                category: None,
                classifications: kinds.iter().map(|kind| (*kind).to_owned()).collect(),
                use_cases: Vec::new(),
            },
            sources: vec![FontSource::Bundled],
            faces: faces
                .iter()
                .map(|(weight, style)| FontFace {
                    postscript_name: name.to_owned(),
                    weight: *weight,
                    weight_range: None,
                    style: *style,
                })
                .collect(),
        }
    }

    fn set(font: &str, weight: Option<u16>, italic: bool) -> SetFont {
        SetFont {
            text: LetteredType::Dialogue,
            font: font.to_owned(),
            weight,
            italic,
        }
    }

    #[test]
    fn a_font_is_found_by_its_kind_or_part_of_its_name() {
        let families = [
            family("Wild Words", &["comic"], &[(400, FontStyle::Normal)]),
            family("Comic Neue", &[], &[(700, FontStyle::Italic)]),
            family("Plain Sans", &["sans-serif"], &[(400, FontStyle::Normal)]),
        ];
        let found = found(&families, "comic");
        assert_eq!(found.len(), 2);
        assert_eq!(found["Comic Neue"], "700 italic");
    }

    #[test]
    fn a_face_the_font_lacks_is_refused() {
        let mut variable = family("Wide", &[], &[(400, FontStyle::Normal)]);
        variable.faces[0].weight_range = Some(FontRange {
            minimum: 100,
            maximum: 900,
        });
        let families = [
            family(
                "Wild Words",
                &[],
                &[(400, FontStyle::Normal), (400, FontStyle::Oblique)],
            ),
            variable,
        ];
        let picked = pick(&families, &set("wild words", None, true))
            .unwrap()
            .unwrap();
        assert_eq!(picked.font, "Wild Words");
        assert_eq!(picked.style, Some(FontStyle::Oblique));
        assert!(pick(&families, &set("", None, false)).unwrap().is_none());
        assert!(pick(&families, &set("Wide", Some(650), false)).is_ok());
        assert!(pick(&families, &set("Wide", None, true)).is_err());
        assert!(pick(&families, &set("Wild Words", Some(700), false)).is_err());
        assert!(pick(&families, &set("Wild Wrds", None, false)).is_err());
    }
}
