//! A teammate's face, drawn on the desk from one of DiceBear's styles, with
//! no image provider and no network: the `face_options` and `make_face`
//! tools, and the face setup gives a new teammate.
//!
//! A face is a recipe ([`AvatarRecipe`]): a style, the variant of each of its
//! parts, the colour of each of its slots, and a seed. The kept PNG is its
//! rendering. Whatever the teammate leaves unchosen is filled from the seed,
//! and the recipe keeps what was filled, so the same recipe draws the same
//! face after the crate changes how it fills one. Asked again in the same
//! style, the stored recipe is the starting point and only what the call
//! names changes; a new style, or a new seed, starts afresh.
//!
//! Only styles whose artwork is CC0 1.0 are here (and enabled in
//! Cargo.toml), so nothing needs credit where a face is shown.

use super::EDGE;
use crate::contract::{AvatarRecipe, FaceMaker, Persona};
use dicebear_core::{Avatar, Style};
use resvg::{tiny_skia, usvg};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::LazyLock;

mod shut;

/// One style the desk draws, as a teammate is told of it.
struct Kept {
    id: &'static str,
    definition: &'static str,
    /// What it draws, in a few words.
    draws: &'static str,
    /// The slots that wear the teammate's bubble colour, and in which tone:
    /// what a face the desk seeds at setup is drawn in, and what
    /// `face_options` suggests.
    wears: &'static [(&'static str, Tone)],
    /// How the desk frames every face in the style, as DiceBear's `scale`
    /// and `translateY`, for one whose features DiceBear places too small or
    /// too low to read in a 28 px circle.
    framing: Option<(f64, f64)>,
    /// Variants the desk neither offers, nor takes, nor fills from a seed,
    /// by part: ones that do not read as a face where it is shown.
    struck: &'static [(&'static str, &'static [&'static str])],
    /// Where in its blink's loop, in percent, the face is held for its
    /// eyes-shut picture: every style here blinks.
    shut_at: f64,
}

/// How a slot wears a bubble colour.
#[derive(Clone, Copy)]
enum Tone {
    /// As the window draws the bubble's mark.
    Mark,
    /// The same hue lit like a screen's glow.
    Neon,
    /// The same hue, dark enough to glow on.
    Screen,
}

/// The styles: creatures, each of which blinks. Each reads as a character in
/// a 28 px circle, and each names its parts' variants (`happy`, `cactus`),
/// so a teammate can choose them without seeing them first.
const STYLES: [Kept; 3] = [
    Kept {
        id: "pixelbot",
        definition: dicebear_styles::PIXELBOT,
        draws: "a pixel face glowing on a dark screen",
        // In the pastel mark the glow is dim, so it glows in the bubble's hue
        // on a screen of that hue.
        wears: &[("glow", Tone::Neon), ("background", Tone::Screen)],
        // DiceBear's face sits small and low on its screen. At 1.1, raised
        // 4%, the eyes and mouth sit inside the circle as one face: the
        // farthest corner of any of them is 48 of the circle's 50.
        framing: Some((1.1, -4.0)),
        // One-block eyes and a two-block mouth vanish in a 28 px circle, and
        // a flat mouth sits so low that the eyes and mouth read apart.
        struck: &[("eyes", &["slim"]), ("mouth", &["tiny", "flat"])],
        // Its blink takes the rows of the eyes away from the top, one each
        // 1% of the loop; at 91% only the bottom row is left, which reads as
        // eyes shut where none at all reads as eyes gone.
        shut_at: 91.0,
    },
    Kept {
        id: "moods",
        definition: dicebear_styles::MOODS,
        draws: "a rounded face showing a mood",
        wears: &[("face", Tone::Mark), ("background", Tone::Screen)],
        framing: None,
        struck: &[],
        // The eyes squashed flattest.
        shut_at: 94.0,
    },
    Kept {
        id: "sprouts",
        definition: dicebear_styles::SPROUTS,
        draws: "a potted plant with a face",
        wears: &[("pot", Tone::Mark), ("background", Tone::Screen)],
        framing: None,
        struck: &[],
        // Inside the span the eyes are held squashed.
        shut_at: 96.0,
    },
];

/// What a call names for a part to leave it off; `null` does the same. No
/// style has a variant by this name.
const LEFT_OFF: &str = "none";

/// The ids of the styles, for the tool's schema.
pub(crate) fn style_ids() -> Vec<&'static str> {
    STYLES.iter().map(|kept| kept.id).collect()
}

/// The longest seed, and the longest name of a part, a variant or a slot.
const MAX_SEED: usize = 200;
const MAX_NAME: usize = 64;

/// A bubble colour by name, in its three tones.
pub(crate) struct Bubble {
    pub(crate) name: &'static str,
    /// The bubble's mark as the window draws it in its light palette
    /// (ui/src/tokens.css, `oklch(72% 0.10 <hue>)`).
    pub(crate) mark: &'static str,
    /// `oklch(88% 0.15 <hue>)`, as bright as Pixelbot's own glows.
    neon: &'static str,
    /// `oklch(26% 0.05 <hue>)`, as dark as Pixelbot's own screens: the
    /// ground every face sits on, so no style's own saturated ground clashes
    /// with the teammate's colour.
    screen: &'static str,
}

/// The bubbles, grey first: a cool near-white glow on a slate screen, at
/// grey's own chroma (0.02 and 0.01).
const BUBBLES: [Bubble; 7] = [
    Bubble {
        name: "grey",
        mark: "#a0a5ab",
        neon: "#ced9e5",
        screen: "#202429",
    },
    Bubble {
        name: "lime",
        mark: "#a5ab5f",
        neon: "#d8e263",
        screen: "#242606",
    },
    Bubble {
        name: "green",
        mark: "#6db78a",
        neon: "#7af5ad",
        screen: "#0b2b1a",
    },
    Bubble {
        name: "teal",
        mark: "#48b8bc",
        neon: "#00f5fd",
        screen: "#002b2d",
    },
    Bubble {
        name: "blue",
        mark: "#69acde",
        neon: "#73e3ff",
        screen: "#0a273a",
    },
    Bubble {
        name: "violet",
        mark: "#9e9ce1",
        neon: "#cec8ff",
        screen: "#22203b",
    },
    Bubble {
        name: "pink",
        mark: "#c78ec4",
        neon: "#ffb3ff",
        screen: "#311b30",
    },
];

impl Bubble {
    fn tone(&self, tone: Tone) -> &'static str {
        match tone {
            Tone::Mark => self.mark,
            Tone::Neon => self.neon,
            Tone::Screen => self.screen,
        }
    }

    /// How a style wears this bubble, slot by slot.
    fn worn_by(&self, kept: &Kept) -> BTreeMap<String, String> {
        kept.wears
            .iter()
            .map(|(slot, tone)| ((*slot).to_string(), self.tone(*tone).to_string()))
            .collect()
    }
}

/// One of a style's parts: the variants the desk offers, how often it is
/// drawn when left to the seed, in percent, and whether some of DiceBear's
/// variants are struck, so a seed must be told which it may pick.
struct Part {
    name: String,
    variants: Vec<String>,
    chance: f64,
    narrowed: bool,
}

/// One of a style's colour slots, with the palette the seed picks from;
/// `background`, which every style has, has none unless the style gives it
/// one, and is transparent when unchosen.
struct Slot {
    name: String,
    palette: Vec<String>,
}

struct Parsed {
    style: Style,
    parts: Vec<Part>,
    slots: Vec<Slot>,
    framing: Option<(f64, f64)>,
}

/// Each style read once: reading one checks it against DiceBear's schema.
/// Its parts and palettes are read from the definition itself, which the
/// crate does not expose.
static PARSED: LazyLock<Vec<Parsed>> = LazyLock::new(|| STYLES.iter().map(parse).collect());

fn parse(kept: &Kept) -> Parsed {
    let style = Style::from_str(kept.definition).expect("a style shipped in dicebear-styles reads");
    let raw: Value =
        serde_json::from_str(kept.definition).expect("a style shipped in dicebear-styles is JSON");
    let parts = raw["components"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, component)| component.get("extends").is_none())
        .map(|(name, component)| {
            let struck = kept
                .struck
                .iter()
                .find(|(part, _)| part == name)
                .map_or(&[][..], |(_, variants)| *variants);
            let all: Vec<String> = component["variants"]
                .as_object()
                .map(|variants| variants.keys().cloned().collect())
                .unwrap_or_default();
            let variants: Vec<String> = all
                .iter()
                .filter(|variant| !struck.contains(&variant.as_str()))
                .cloned()
                .collect();
            Part {
                name: name.clone(),
                narrowed: variants.len() < all.len(),
                variants,
                chance: component["probability"].as_f64().unwrap_or(100.0),
            }
        })
        .collect();
    let mut slots: Vec<Slot> = raw["colors"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, color)| Slot {
            name: name.clone(),
            palette: color["values"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(hex)
                .collect(),
        })
        .collect();
    if !slots.iter().any(|slot| slot.name == "background") {
        slots.push(Slot {
            name: "background".to_string(),
            palette: Vec::new(),
        });
    }
    Parsed {
        style,
        parts,
        slots,
        framing: kept.framing,
    }
}

/// A style by its id, or the refusal that names the ones there are.
fn style(id: &str) -> Result<(&'static Kept, &'static Parsed), String> {
    STYLES
        .iter()
        .zip(PARSED.iter())
        .find(|(kept, _)| kept.id == id)
        .ok_or_else(|| {
            let ids: Vec<&str> = STYLES.iter().map(|kept| kept.id).collect();
            format!(
                "There is no style called “{}”. The styles are: {}.",
                clipped(id),
                ids.join(", ")
            )
        })
}

/// What a teammate whose face is in a style the desk no longer draws is
/// told: its picture stays, and a new face takes one of the styles there are.
fn gone(id: &str) -> String {
    format!(
        "Your face is in the {} style, which Hotline no longer draws. Your picture stays as it is; to change it, make a new face in one of: {}.",
        clipped(id),
        style_ids().join(", ")
    )
}

/// `#rrggbb`, lowercased; nothing else is a colour here.
fn hex(value: &str) -> Option<String> {
    let digits = value.strip_prefix('#')?;
    (digits.len() == 6 && digits.chars().all(|digit| digit.is_ascii_hexdigit()))
        .then(|| format!("#{}", digits.to_ascii_lowercase()))
}

/// A name from the call, cut short enough to repeat in a refusal.
fn clipped(name: &str) -> String {
    name.chars().take(MAX_NAME).collect()
}

/// What a `make_face` call asks for, checked against its style.
pub(crate) struct Ask {
    style: String,
    parts: BTreeMap<String, Option<String>>,
    colors: BTreeMap<String, String>,
    seed: Option<String>,
}

impl Ask {
    /// The call's arguments, every name checked against the style, every
    /// colour a `#rrggbb` and every string bounded. A refusal names what is
    /// allowed, so the next call can differ.
    pub(crate) fn read(arguments: &Value, current: Option<&AvatarRecipe>) -> Result<Self, String> {
        let id = arguments
            .get("style")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "make_face needs a `style`; face_options lists them.".to_string())?;
        let (kept, parsed) = style(id).map_err(|refusal| match current {
            Some(recipe) if recipe.style == id => gone(id),
            _ => refusal,
        })?;
        let mut parts = BTreeMap::new();
        for (name, variant) in object(arguments, "parts")? {
            let part = parsed
                .parts
                .iter()
                .find(|part| part.name == *name)
                .ok_or_else(|| {
                    let names: Vec<&str> =
                        parsed.parts.iter().map(|part| part.name.as_str()).collect();
                    format!(
                        "{} has no part called “{}”. Its parts are: {}.",
                        kept.id,
                        clipped(name),
                        names.join(", ")
                    )
                })?;
            let variant = match variant {
                Value::Null => None,
                Value::String(none) if none == LEFT_OFF => None,
                Value::String(variant) if part.variants.contains(variant) => Some(variant.clone()),
                other => {
                    return Err(format!(
                        "{}'s {} has no variant {}. Use one of: {}; or \"none\" to leave it off.",
                        kept.id,
                        part.name,
                        clipped(&other.to_string()),
                        part.variants.join(", ")
                    ));
                }
            };
            parts.insert(part.name.clone(), variant);
        }
        let mut colors = BTreeMap::new();
        for (name, value) in object(arguments, "colors")? {
            let slot = parsed
                .slots
                .iter()
                .find(|slot| slot.name == *name)
                .ok_or_else(|| {
                    let names: Vec<&str> =
                        parsed.slots.iter().map(|slot| slot.name.as_str()).collect();
                    format!(
                        "{} has no colour slot called “{}”. Its slots are: {}.",
                        kept.id,
                        clipped(name),
                        names.join(", ")
                    )
                })?;
            let color = value.as_str().and_then(hex).ok_or_else(|| {
                format!(
                    "The {} colour must be a #rrggbb hex colour, such as #69acde; {} is not.",
                    slot.name,
                    clipped(&value.to_string())
                )
            })?;
            colors.insert(slot.name.clone(), color);
        }
        let seed = match arguments.get("seed") {
            None | Some(Value::Null) => None,
            Some(Value::String(seed))
                if !seed.trim().is_empty() && seed.chars().count() <= MAX_SEED =>
            {
                Some(seed.clone())
            }
            Some(_) => return Err(format!("A seed is a string of 1 to {MAX_SEED} characters.")),
        };
        Ok(Self {
            style: kept.id.to_string(),
            parts,
            colors,
            seed,
        })
    }
}

/// The object under `key`, or none; anything else there is refused.
fn object<'a>(arguments: &'a Value, key: &str) -> Result<Vec<(&'a String, &'a Value)>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(entries)) => Ok(entries.iter().collect()),
        Some(_) => Err(format!(
            "`{key}` is an object of names to values, such as {{\"eyes\": \"happy\"}}."
        )),
    }
}

/// A face: its recipe, the PNG it draws, the same face with its eyes shut
/// when its style blinks, and the colours the call chose that nothing drawn
/// uses (a pattern's colour with no pattern).
pub(crate) struct Face {
    pub(crate) recipe: AvatarRecipe,
    pub(crate) png: Vec<u8>,
    pub(crate) shut: Option<Vec<u8>>,
    pub(crate) not_drawn: Vec<String>,
}

/// The face `ask` makes. In the style of `current` with its seed (or none
/// named), `current`'s parts and colours stand but for what `ask` names;
/// otherwise it starts afresh, from `ask`'s seed or `default_seed`.
pub(crate) fn compose(
    ask: Ask,
    current: Option<&AvatarRecipe>,
    default_seed: &str,
    made_by: FaceMaker,
) -> Result<Face, String> {
    let (recipe, not_drawn) = resolve(ask, current, default_seed, made_by)?;
    let png = png(&recipe)?;
    let shut = shut(&recipe, &png);
    Ok(Face {
        recipe,
        png,
        shut,
        not_drawn,
    })
}

/// The recipe `ask` makes, as [`compose`] reads it, with the colours the
/// call chose that nothing drawn uses; nothing rendered.
fn resolve(
    ask: Ask,
    current: Option<&AvatarRecipe>,
    default_seed: &str,
    made_by: FaceMaker,
) -> Result<(AvatarRecipe, Vec<String>), String> {
    let (_, parsed) = style(&ask.style)?;
    let kept = current.filter(|recipe| {
        recipe.style == ask.style && ask.seed.as_ref().is_none_or(|seed| *seed == recipe.seed)
    });
    let seed = ask
        .seed
        .or_else(|| kept.map(|recipe| recipe.seed.clone()))
        .unwrap_or_else(|| default_seed.to_string());
    let mut parts = BTreeMap::new();
    let mut colors = BTreeMap::new();
    if let Some(recipe) = kept {
        // A part or slot a later crate dropped is not carried on.
        parts.extend(recipe.parts.iter().filter_map(|(name, variant)| {
            let part = parsed.parts.iter().find(|part| part.name == *name)?;
            variant
                .as_ref()
                .is_none_or(|variant| part.variants.contains(variant))
                .then(|| (name.clone(), variant.clone()))
        }));
        colors.extend(
            recipe
                .colors
                .iter()
                .filter(|(name, _)| parsed.slots.iter().any(|slot| slot.name == **name))
                .map(|(name, color)| (name.clone(), color.clone())),
        );
    }
    let asked_colors = ask.colors;
    parts.extend(ask.parts);
    colors.extend(asked_colors.clone());
    let drawn = draw(parsed, &parts, &colors, &seed, false)?;
    let resolved = &drawn.to_json()["options"];
    let recipe = AvatarRecipe {
        style: ask.style,
        parts: parsed
            .parts
            .iter()
            .map(|part| {
                let variant = first(&resolved[format!("{}Variant", part.name)]);
                (part.name.clone(), variant)
            })
            .collect(),
        colors: parsed
            .slots
            .iter()
            .filter_map(|slot| {
                let color = first(&resolved[format!("{}Color", slot.name)])?;
                Some((slot.name.clone(), hex(&color)?))
            })
            .collect(),
        seed,
        made_by,
    };
    let mut not_drawn = Vec::new();
    for name in asked_colors.keys() {
        if !recipe.colors.contains_key(name) {
            not_drawn.push(format!("the {name} colour: nothing drawn uses it"));
        }
    }
    Ok((recipe, not_drawn))
}

/// A resolved option's value: a string, or the first of a list.
fn first(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => items.first().and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

/// DiceBear's drawing of the chosen parts and colours, the rest from `seed`,
/// with its blink playing when `blinking` and nothing else ever moving.
fn draw(
    parsed: &Parsed,
    parts: &BTreeMap<String, Option<String>>,
    colors: &BTreeMap<String, String>,
    seed: &str,
    blinking: bool,
) -> Result<Avatar, String> {
    let mut options = Map::new();
    options.insert("seed".into(), json!(seed));
    if blinking {
        options.insert("blinkAnimation".into(), json!(true));
    }
    for (name, variant) in parts {
        match variant {
            Some(variant) => {
                options.insert(format!("{name}Variant"), json!(variant));
                options.insert(format!("{name}Probability"), json!(100));
            }
            None => {
                options.insert(format!("{name}Probability"), json!(0));
            }
        }
    }
    // A part left to the seed picks among the variants not struck.
    for part in &parsed.parts {
        if part.narrowed && !parts.contains_key(&part.name) {
            options.insert(format!("{}Variant", part.name), json!(part.variants));
        }
    }
    for (name, color) in colors {
        options.insert(format!("{name}Color"), json!([color]));
    }
    if let Some((scale, raised)) = parsed.framing {
        options.insert("scale".into(), json!(scale));
        options.insert("translateY".into(), json!(raised));
    }
    Avatar::new(&parsed.style, Value::Object(options))
        .map_err(|_| "The face could not be drawn.".to_string())
}

/// The recipe as SVG.
pub(crate) fn svg(recipe: &AvatarRecipe) -> Result<String, String> {
    let (_, parsed) = style(&recipe.style)?;
    let drawn = draw(parsed, &recipe.parts, &recipe.colors, &recipe.seed, false)?;
    Ok(drawn.to_svg().to_string())
}

/// The recipe as it is kept: the drawing filling a 512 px square, as a PNG,
/// transparent wherever the style is, and with no alpha channel when no
/// pixel is.
pub(crate) fn png(recipe: &AvatarRecipe) -> Result<Vec<u8>, String> {
    picture(&svg(recipe)?)
}

/// The same face with its eyes shut, kept like its picture: none for a
/// style the desk no longer draws, or eyes a blink does not change
/// (pixelbot's one-row `soft` eyes).
pub(crate) fn shut(recipe: &AvatarRecipe, picture_png: &[u8]) -> Option<Vec<u8>> {
    let (kept, parsed) = style(&recipe.style).ok()?;
    let at = kept.shut_at;
    let drawn = draw(parsed, &recipe.parts, &recipe.colors, &recipe.seed, true).ok()?;
    let frozen = shut::frozen(drawn.to_svg(), at, &drawing_options())?;
    let png = picture(&frozen).ok()?;
    (png != picture_png).then_some(png)
}

/// DiceBear's styles embed no images; refusing any keeps a drawing from
/// ever reading a file.
fn drawing_options() -> usvg::Options<'static> {
    usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    }
}

/// A drawing as a face is kept: filling a 512 px square, as a PNG.
fn picture(svg: &str) -> Result<Vec<u8>, String> {
    let failed = || "The face could not be drawn.".to_string();
    let tree = usvg::Tree::from_str(svg, &drawing_options()).map_err(|_| failed())?;
    let mut pixmap = tiny_skia::Pixmap::new(EDGE, EDGE).ok_or_else(failed)?;
    let size = tree.size();
    let edge = EDGE as f32;
    let fit = tiny_skia::Transform::from_scale(edge / size.width(), edge / size.height());
    resvg::render(&tree, fit, &mut pixmap.as_mut());
    let straight: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    let picture = image::RgbaImage::from_raw(EDGE, EDGE, straight).ok_or_else(failed)?;
    super::kept_png(picture)
}

/// The face setup gives a teammate at once: a style picked from its face
/// seed (its id unless a draft named one), wearing its bubble colour, the
/// rest from the same seed. Seeded by the desk, so the teammate knows to make
/// its own.
pub(crate) fn seeded(persona: &Persona) -> Result<Face, String> {
    let seed = persona.face_seed.as_deref().unwrap_or(&persona.id);
    compose(
        setup_ask(seed, bubble(persona)),
        None,
        seed,
        FaceMaker::Desk,
    )
}

/// What setup asks for a face seeded from `seed` wearing `bubble`.
fn setup_ask(seed: &str, bubble: &Bubble) -> Ask {
    let digest = Sha256::digest(seed.as_bytes());
    let kept = &STYLES[usize::from(digest[0]) % STYLES.len()];
    Ask {
        style: kept.id.to_string(),
        parts: BTreeMap::new(),
        colors: bubble.worn_by(kept),
        seed: None,
    }
}

/// The longest face seed a draft or `avatar.preview` takes; `MAX_SEED` is
/// the longer limit `make_face` takes from a teammate.
const DRAFT_SEED_MAX: usize = 64;

/// A face seed as a client names one: 1 to 64 letters, digits, `-` and `_`,
/// so it is bounded and says nothing but itself.
pub(crate) fn checked_seed(seed: &str) -> Result<&str, String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if seed.is_empty() || seed.len() > DRAFT_SEED_MAX || !seed.chars().all(plain) {
        return Err(format!(
            "A face seed is 1 to {DRAFT_SEED_MAX} letters, digits, `-` and `_`."
        ));
    }
    Ok(seed)
}

/// The face [`seeded`] draws for a teammate made with `seed` as its draft's
/// face seed, as SVG: in the bubble a draft with that seed is given
/// ([`own_bubble`] of the seed), and with nothing rendered, written or kept.
pub(crate) fn preview(seed: &str) -> Result<String, String> {
    let seed = checked_seed(seed)?;
    let (recipe, _) = resolve(
        setup_ask(seed, own_bubble(seed)),
        None,
        seed,
        FaceMaker::Desk,
    )?;
    svg(&recipe)
}

/// The colour a teammate's bubbles are: the one the person picked, else its
/// own, from its id as the window works it out (`ownBubble` in
/// ui/src/bubbles.ts).
pub(crate) fn bubble(persona: &Persona) -> &'static Bubble {
    let named = persona
        .bubble
        .as_deref()
        .and_then(|name| BUBBLES.iter().find(|bubble| bubble.name == name));
    named.unwrap_or_else(|| own_bubble(&persona.id))
}

/// The bubble a teammate whose id is `key` has before one is picked, as
/// `ownBubble` works it out. A teammate made from a face seed is given the
/// one its seed has, so the face it wears and its bubbles are one colour.
pub(crate) fn own_bubble(key: &str) -> &'static Bubble {
    let mut hash: u64 = 0;
    for unit in key.encode_utf16() {
        hash = (hash * 31 + u64::from(unit)) % 1_000_003;
    }
    // Face hue 0 is gold, which has no bubble of its own: grey. The rest
    // are the bubbles in hue order.
    let index = usize::try_from(hash % 7).expect("less than seven");
    &BUBBLES[index]
}

/// `face_options` with no style: every style, the teammate's face now, and
/// its bubble colour.
pub(crate) fn styles_answer(persona: &Persona) -> Value {
    let bubble = bubble(persona);
    let styles: Vec<Value> = STYLES
        .iter()
        .map(|kept| {
            json!({
                "style": kept.id,
                "draws": kept.draws,
                "yourColors": bubble.worn_by(kept),
            })
        })
        .collect();
    let recipe = persona
        .avatar
        .as_ref()
        .and_then(|avatar| avatar.recipe.as_ref());
    let current = match (&persona.avatar, recipe) {
        (Some(_), Some(recipe)) => json!(recipe),
        (Some(_), None) => json!("a picture that is not a face from these styles"),
        (None, _) => json!("none: people see your initial"),
    };
    let mut answer = json!({
        "styles": styles,
        "current": current,
        "bubble": { "name": bubble.name, "hex": bubble.mark },
        "note": "Ask with a style for its parts and colours. yourColors is your bubble colour as that style wears it.",
    });
    if let Some(recipe) = recipe.filter(|recipe| style(&recipe.style).is_err()) {
        answer["currentStyleGone"] = json!(gone(&recipe.style));
    }
    answer
}

/// `face_options` for one style: its parts with their variants, how often
/// an optional part is drawn when left to the seed, and its colour slots
/// with their palettes.
pub(crate) fn style_answer(id: &str, persona: &Persona) -> Result<Value, String> {
    let (kept, parsed) = style(id)?;
    let parts: Vec<Value> = parsed
        .parts
        .iter()
        .map(|part| {
            let mut entry = json!({ "part": part.name, "variants": part.variants });
            if part.chance < 100.0 {
                entry["drawnPercent"] = json!(part.chance);
            }
            entry
        })
        .collect();
    let colors: Vec<Value> = parsed
        .slots
        .iter()
        .map(|slot| json!({ "slot": slot.name, "palette": slot.palette }))
        .collect();
    Ok(json!({
        "style": kept.id,
        "draws": kept.draws,
        "parts": parts,
        "colors": colors,
        "yourColors": bubble(persona).worn_by(kept),
        "note": "A part you leave out of make_face is filled from the seed; \"none\" leaves it off. drawnPercent is how often an optional part is drawn when left to the seed. A colour takes any #rrggbb, not only its palette.",
    }))
}

#[cfg(test)]
mod tests;
