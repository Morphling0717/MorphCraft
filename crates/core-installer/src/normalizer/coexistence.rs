use crate::component::MavenCoordinate;
use crate::version_json::{ArgumentEntry, LibrarySpec};

use super::{
    TWEAKER_FML, TWEAKER_FML_LEGACY, TWEAKER_LITELOADER, TWEAKER_OPTIFINE, TWEAKER_OPTIFINE_FORGE,
};

pub(super) fn apply_tweakers_tail_dedup(existing: &mut Vec<String>, incoming: &[String]) {
    for tw in incoming {
        existing.retain(|e| e != tw);
        existing.push(tw.clone());
    }
}

pub(super) fn is_optifine_or_of_launchwrapper(name: &str) -> bool {
    let Some(c) = MavenCoordinate::parse(name) else {
        return false;
    };
    c.group_id == "optifine"
        && matches!(
            c.artifact_id.as_str(),
            "OptiFine" | "launchwrapper-of" | "launchwrapper"
        )
}

pub(super) fn make_optifine_installer_library(version: &str) -> LibrarySpec {
    LibrarySpec {
        name: format!("optifine:OptiFine:{version}:installer"),
        downloads: None,
        url: None,
        natives: None,
        extract: None,
        rules: None,
        checksums: None,
        clientreq: None,
    }
}

pub(super) fn clear_tweak_classes_from_args(
    legacy: &mut Option<String>,
    structured_game: &mut Vec<ArgumentEntry>,
) {
    if let Some(s) = legacy.as_mut() {
        let toks = split_simple_tokens(s);
        let mut cleaned = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            if toks[i] == "--tweakClass" && i + 1 < toks.len() {
                i += 2;
            } else {
                cleaned.push(toks[i].clone());
                i += 1;
            }
        }
        *s = cleaned.join(" ");
    }

    let mut cleaned_entries = Vec::with_capacity(structured_game.len());
    let mut i = 0;
    while i < structured_game.len() {
        let is_tw = matches!(&structured_game[i], ArgumentEntry::Simple(s) if s == "--tweakClass");
        if is_tw && i + 1 < structured_game.len() {
            i += 2;
        } else {
            cleaned_entries.push(structured_game[i].clone());
            i += 1;
        }
    }
    *structured_game = cleaned_entries;
}

/// Reorders `--tweakClass` pairs in LaunchWrapper arguments to guarantee exact iron sequence:
/// `[FMLTweaker, OptiFineForgeTweaker, LiteLoaderTweaker, ...other custom tweakers]`.
pub(super) fn reorder_launchwrapper_tweakers(
    tokens: Vec<String>,
    has_forge: bool,
    has_optifine: bool,
    has_liteloader: bool,
) -> Vec<String> {
    let mut non_tweaker = Vec::with_capacity(tokens.len());
    let mut found_tweakers: Vec<String> = Vec::new();
    let mut fml_tweaker_seen: Option<String> = None;

    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "--tweakClass" && i + 1 < tokens.len() {
            let mut tw = tokens[i + 1].clone();
            if has_forge && tw == TWEAKER_OPTIFINE {
                tw = TWEAKER_OPTIFINE_FORGE.to_string();
            } else if !has_forge && tw == TWEAKER_OPTIFINE_FORGE {
                tw = TWEAKER_OPTIFINE.to_string();
            }
            if tw == TWEAKER_FML || tw == TWEAKER_FML_LEGACY {
                fml_tweaker_seen = Some(tw);
            } else if !found_tweakers.contains(&tw) {
                found_tweakers.push(tw);
            }
            i += 2;
        } else {
            non_tweaker.push(tokens[i].clone());
            i += 1;
        }
    }

    let mut ordered_tweakers = Vec::new();
    if let Some(fml) = fml_tweaker_seen {
        ordered_tweakers.push(fml);
    }

    let optifine_tw = if has_forge {
        TWEAKER_OPTIFINE_FORGE
    } else {
        TWEAKER_OPTIFINE
    };
    if has_optifine || found_tweakers.iter().any(|t| t == optifine_tw) {
        found_tweakers.retain(|t| t != TWEAKER_OPTIFINE && t != TWEAKER_OPTIFINE_FORGE);
        ordered_tweakers.push(optifine_tw.to_string());
    }

    if has_liteloader || found_tweakers.iter().any(|t| t == TWEAKER_LITELOADER) {
        found_tweakers.retain(|t| t != TWEAKER_LITELOADER);
        ordered_tweakers.push(TWEAKER_LITELOADER.to_string());
    }

    ordered_tweakers.extend(found_tweakers);

    let mut out = Vec::with_capacity(non_tweaker.len() + ordered_tweakers.len() * 2);
    out.extend(non_tweaker);
    for tw in ordered_tweakers {
        out.push("--tweakClass".to_string());
        out.push(tw);
    }
    out
}

pub(super) fn reorder_structured_game_tweakers(
    entries: Vec<ArgumentEntry>,
    has_forge: bool,
    has_optifine: bool,
    has_liteloader: bool,
) -> Vec<ArgumentEntry> {
    let mut simple_tokens = Vec::new();
    let mut conditionals = Vec::new();
    for e in entries {
        match e {
            ArgumentEntry::Simple(s) => simple_tokens.push(s),
            other => conditionals.push(other),
        }
    }
    let reordered =
        reorder_launchwrapper_tweakers(simple_tokens, has_forge, has_optifine, has_liteloader);
    let mut out: Vec<ArgumentEntry> = reordered.into_iter().map(ArgumentEntry::Simple).collect();
    out.extend(conditionals);
    out
}

pub(super) fn split_simple_tokens(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<char> = None;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match in_quote {
            Some(q) => {
                if c == '\\'
                    && let Some(&next) = chars.peek()
                    && (next == q || next == '\\')
                {
                    current.push(chars.next().unwrap());
                } else if c == q {
                    in_quote = None;
                } else {
                    current.push(c);
                }
            }
            None => {
                if c.is_whitespace() {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else if c == '"' || c == '\'' {
                    in_quote = Some(c);
                } else {
                    current.push(c);
                }
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}
