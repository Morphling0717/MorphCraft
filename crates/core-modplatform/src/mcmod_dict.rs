// Embedded MCMOD bilingual dictionary dataset derived from HMCL's `mod.csv` & `modpack.csv`
// (Copyright (C) 2026 The HMCL Authors & mcmod.cn, licensed under GPL-3.0-or-later).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::OnceLock;

use crate::models::PlatformSource;

const MOD_CSV_ZST: &[u8] = include_bytes!("../assets/mcmod_mod.csv.zst");
const MODPACK_CSV_ZST: &[u8] = include_bytes!("../assets/mcmod_modpack.csv.zst");

#[derive(Debug, Clone)]
pub struct McmodEntry {
    pub mcmod_id: u32,
    pub is_modpack: bool,
    pub curseforge_slug: String,
    pub modrinth_slug: String,
    pub zh_name: String,
    pub en_name: String,
    pub abbr: String,
    pub mod_ids: Vec<String>,
}

impl McmodEntry {
    pub fn mcmod_url(&self) -> String {
        if self.is_modpack {
            format!("https://www.mcmod.cn/modpack/{}.html", self.mcmod_id)
        } else {
            format!("https://www.mcmod.cn/class/{}.html", self.mcmod_id)
        }
    }

    pub fn display_zh_title(&self) -> Option<&str> {
        let trimmed = self.zh_name.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Best English search term to query international platforms (Modrinth / CurseForge).
    pub fn preferred_english_query(&self) -> &str {
        if !self.en_name.trim().is_empty() {
            self.en_name.trim()
        } else if !self.modrinth_slug.is_empty() {
            self.modrinth_slug.as_str()
        } else if !self.curseforge_slug.is_empty() {
            self.curseforge_slug.as_str()
        } else {
            self.zh_name.trim()
        }
    }
}

struct SearchableMeta {
    zh_lower: String,
    zh_compact: String,
    zh_char_len: i64,
    abbr_lower: String,
    en_lower: String,
}

struct CategoryIndex {
    entries: Vec<McmodEntry>,
    search_meta: Vec<SearchableMeta>,
    by_modrinth_slug: HashMap<String, usize>,
    by_curseforge_slug: HashMap<String, usize>,
    by_mod_id: HashMap<String, usize>,
    by_compact_name: HashMap<String, usize>,
}

impl CategoryIndex {
    fn from_zst(compressed: &[u8], is_modpack: bool) -> Self {
        let raw_bytes = zstd::stream::decode_all(Cursor::new(compressed)).unwrap_or_default();
        let text = String::from_utf8_lossy(&raw_bytes);

        let cap = if is_modpack { 1_600 } else { 32_000 };
        let mut entries = Vec::with_capacity(cap);
        let mut search_meta = Vec::with_capacity(cap);
        let mut by_modrinth_slug = HashMap::new();
        let mut by_curseforge_slug = HashMap::new();
        let mut by_mod_id = HashMap::new();
        let mut by_compact_name = HashMap::with_capacity(cap * 2);

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split(',').collect();
            if fields.len() < 4 {
                continue;
            }
            let Ok(mcmod_id) = fields[0].trim().parse::<u32>() else {
                continue;
            };
            let cf_slug = decode_hmcl_csv_field(fields[1]).trim().to_ascii_lowercase();
            let mr_slug = decode_hmcl_csv_field(fields[2]).trim().to_ascii_lowercase();
            let zh_name = decode_hmcl_csv_field(fields[3]).trim().to_string();
            let en_name = fields
                .get(4)
                .map(|s| decode_hmcl_csv_field(s).trim().to_string())
                .unwrap_or_default();
            let abbr = fields
                .get(5)
                .map(|s| decode_hmcl_csv_field(s).trim().to_string())
                .unwrap_or_default();
            let mod_ids: Vec<String> = if !is_modpack {
                fields
                    .get(6)
                    .map(|s| {
                        decode_hmcl_csv_field(s)
                            .split(';')
                            .map(|id| id.trim().to_ascii_lowercase())
                            .filter(|id| !id.is_empty())
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            let idx = entries.len();
            if !mr_slug.is_empty() {
                by_modrinth_slug.entry(mr_slug.clone()).or_insert(idx);
                let ck = normalize_compact_key(&mr_slug);
                if ck.len() >= 3 {
                    by_compact_name.entry(ck).or_insert(idx);
                }
            }
            if !cf_slug.is_empty() {
                by_curseforge_slug.entry(cf_slug.clone()).or_insert(idx);
                let ck = normalize_compact_key(&cf_slug);
                if ck.len() >= 3 {
                    by_compact_name.entry(ck).or_insert(idx);
                }
            }
            if !en_name.is_empty() {
                let ck = normalize_compact_key(&en_name);
                if ck.len() >= 3 {
                    by_compact_name.entry(ck).or_insert(idx);
                }
            }
            if !zh_name.is_empty() {
                let ck = normalize_compact_key(&zh_name);
                if ck.len() >= 2 {
                    by_compact_name.entry(ck).or_insert(idx);
                }
            }
            for mid in &mod_ids {
                by_mod_id.entry(mid.clone()).or_insert(idx);
            }

            let zh_lower = zh_name.to_ascii_lowercase();
            let zh_compact: String = zh_lower.chars().filter(|c| !c.is_whitespace()).collect();
            let zh_char_len = zh_lower.chars().count() as i64;
            let abbr_lower = abbr.to_ascii_lowercase();
            let en_lower = en_name.to_ascii_lowercase();
            search_meta.push(SearchableMeta {
                zh_lower,
                zh_compact,
                zh_char_len,
                abbr_lower,
                en_lower,
            });

            entries.push(McmodEntry {
                mcmod_id,
                is_modpack,
                curseforge_slug: cf_slug,
                modrinth_slug: mr_slug,
                zh_name,
                en_name,
                abbr,
                mod_ids,
            });
        }

        Self {
            entries,
            search_meta,
            by_modrinth_slug,
            by_curseforge_slug,
            by_mod_id,
            by_compact_name,
        }
    }

    fn enrich(
        &self,
        platform: PlatformSource,
        slug: &str,
        mod_id: Option<&str>,
    ) -> Option<&McmodEntry> {
        let slug_lower = slug.trim().to_ascii_lowercase();
        if !slug_lower.is_empty() {
            let lookup_slug = |s: &str| match platform {
                PlatformSource::Modrinth => self
                    .by_modrinth_slug
                    .get(s)
                    .or_else(|| self.by_curseforge_slug.get(s)),
                PlatformSource::CurseForge => self
                    .by_curseforge_slug
                    .get(s)
                    .or_else(|| self.by_modrinth_slug.get(s)),
            };
            if let Some(&idx) = lookup_slug(&slug_lower) {
                return self.entries.get(idx);
            }
            // Loader-port slug fallback (e.g. `create-fabric` -> `create`, `jei-neoforge` -> `jei`)
            for suffix in ["-fabric", "-forge", "-neoforge", "-quilt", "-reforged"] {
                if let Some(stripped) = slug_lower.strip_suffix(suffix)
                    && stripped.len() >= 3
                    && let Some(&idx) = lookup_slug(stripped)
                {
                    return self.entries.get(idx);
                }
            }
        }
        if let Some(mid) = mod_id {
            let mid_lower = mid.trim().to_ascii_lowercase();
            if let Some(&idx) = self.by_mod_id.get(&mid_lower) {
                return self.entries.get(idx);
            }
        }
        None
    }

    fn search(&self, raw_query: &str, max_results: usize) -> Vec<&McmodEntry> {
        let q = raw_query.trim();
        if q.is_empty() || max_results == 0 {
            return Vec::new();
        }
        let q_lower = q.to_ascii_lowercase();
        let q_compact: String = q_lower.chars().filter(|c| !c.is_whitespace()).collect();
        let check_compact = q_compact.chars().count() >= 2;

        let mut scored: Vec<(i64, u32, usize)> = Vec::new();
        for (idx, (entry, sm)) in self.entries.iter().zip(self.search_meta.iter()).enumerate() {
            let mut score: i64 = 0;

            if !sm.zh_lower.is_empty() {
                if sm.zh_lower == q_lower {
                    score = score.max(10_000);
                } else if sm.zh_lower.starts_with(&q_lower) {
                    let len_penalty = sm.zh_char_len.min(60);
                    score = score.max(7_000 - len_penalty * 10);
                } else if sm.zh_lower.contains(&q_lower) {
                    let len_penalty = sm.zh_char_len.min(80);
                    score = score.max(5_000 - len_penalty * 10);
                } else if check_compact && sm.zh_compact.contains(&q_compact) {
                    score = score.max(4_200);
                }
            }

            if !sm.abbr_lower.is_empty() {
                let exact_abbr = sm.abbr_lower == q_lower
                    || sm
                        .abbr_lower
                        .split([';', '/', '|', '、', ','])
                        .map(str::trim)
                        .any(|part| !part.is_empty() && part == q_lower);
                if exact_abbr {
                    score = score.max(9_800);
                } else if sm.abbr_lower.starts_with(&q_lower) && q_lower.len() >= 2 {
                    score = score.max(6_500);
                }
            }

            if !sm.en_lower.is_empty() {
                if sm.en_lower == q_lower {
                    score = score.max(9_200);
                } else if sm.en_lower.starts_with(&q_lower) && q_lower.len() >= 3 {
                    score = score.max(6_000);
                } else if sm.en_lower.contains(&q_lower) && q_lower.len() >= 3 {
                    score = score.max(3_500);
                }
            }

            if entry.modrinth_slug == q_lower || entry.curseforge_slug == q_lower {
                score = score.max(9_500);
            } else if entry.mod_ids.iter().any(|m| m == &q_lower) {
                score = score.max(9_300);
            }

            if score == 0 {
                continue;
            }

            // Strongly prefer entries that actually map to Modrinth or CurseForge slugs
            if !entry.modrinth_slug.is_empty() && !entry.curseforge_slug.is_empty() {
                score += 600;
            } else if !entry.modrinth_slug.is_empty() || !entry.curseforge_slug.is_empty() {
                score += 350;
            } else if !entry.en_name.is_empty() {
                score += 100;
            }

            scored.push((score, entry.mcmod_id, idx));
        }

        // Highest score first; smaller `mcmod_id` (classic / foundational mods) breaks ties
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.truncate(max_results);
        scored
            .into_iter()
            .filter_map(|(_, _, idx)| self.entries.get(idx))
            .collect()
    }
}

pub struct McmodDictionary {
    mods: CategoryIndex,
    modpacks: CategoryIndex,
}

impl McmodDictionary {
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<McmodDictionary> = OnceLock::new();
        INSTANCE.get_or_init(|| Self {
            mods: CategoryIndex::from_zst(MOD_CSV_ZST, false),
            modpacks: CategoryIndex::from_zst(MODPACK_CSV_ZST, true),
        })
    }

    pub fn mod_entry_count(&self) -> usize {
        self.mods.entries.len()
    }

    pub fn modpack_entry_count(&self) -> usize {
        self.modpacks.entries.len()
    }

    pub fn enrich(
        &self,
        is_modpack: bool,
        platform: PlatformSource,
        slug: &str,
        mod_id: Option<&str>,
    ) -> Option<&McmodEntry> {
        if is_modpack {
            self.modpacks
                .enrich(platform, slug, None)
                .or_else(|| self.mods.enrich(platform, slug, mod_id))
        } else {
            self.mods.enrich(platform, slug, mod_id)
        }
    }

    pub fn find_by_mod_id(&self, mod_id: &str) -> Option<&McmodEntry> {
        let lower = mod_id.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        self.mods
            .by_mod_id
            .get(&lower)
            .and_then(|&idx| self.mods.entries.get(idx))
    }

    /// O(1) exact normalized lookup against `en_name`, `zh_name`, `modrinth_slug`, and `curseforge_slug`
    /// for locally patched or Chinese-translated modpack overrides whose binary hashes changed.
    pub fn find_by_exact_name(&self, raw_name: &str) -> Option<&McmodEntry> {
        let slug_lower = raw_name.trim().to_ascii_lowercase();
        if let Some(&idx) = self
            .mods
            .by_modrinth_slug
            .get(&slug_lower)
            .or_else(|| self.mods.by_curseforge_slug.get(&slug_lower))
        {
            return self.mods.entries.get(idx);
        }
        let norm = normalize_compact_key(raw_name);
        if norm.chars().count() < 2 || (!contains_cjk(&norm) && norm.len() < 3) {
            return None;
        }
        self.mods
            .by_compact_name
            .get(&norm)
            .and_then(|&idx| self.mods.entries.get(idx))
    }

    /// Returns the paired slug on the opposite platform (Modrinth <-> CurseForge) for 4D dedup.
    pub fn paired_slug(&self, is_modpack: bool, from: PlatformSource, slug: &str) -> Option<&str> {
        let entry = self.enrich(is_modpack, from, slug, None)?;
        let other = match from {
            PlatformSource::Modrinth => entry.curseforge_slug.as_str(),
            PlatformSource::CurseForge => entry.modrinth_slug.as_str(),
        };
        (!other.is_empty()).then_some(other)
    }

    pub fn search_entries(
        &self,
        raw_query: &str,
        is_modpack: bool,
        limit: usize,
    ) -> Vec<&McmodEntry> {
        if is_modpack {
            let mut hits = self.modpacks.search(raw_query, limit);
            if hits.is_empty() {
                hits = self.mods.search(raw_query, limit);
            }
            hits
        } else {
            self.mods.search(raw_query, limit)
        }
    }

    /// Detects Chinese characters or well-known MCMOD abbreviations (e.g., `JEI`, `AE2`, `IC2`)
    /// and translates the user query into an upstream English query + priority platform slugs.
    pub fn translate_search_query(
        &self,
        raw_query: &str,
        is_modpack: bool,
    ) -> Option<TranslatedSearchQuery> {
        let q = raw_query.trim();
        if q.is_empty() {
            return None;
        }
        let has_cjk = contains_cjk(q);
        let hits = self.search_entries(q, is_modpack, 6);
        if hits.is_empty() {
            // Mixed CJK + English queries (e.g. "光影 Iris", "小地图 Xaero") often have no exact
            // combined MCMOD row; extract the ASCII tokens so upstream Modrinth/CurseForge search works.
            if has_cjk {
                let ascii_tokens: Vec<&str> = q
                    .split_whitespace()
                    .filter(|tok| {
                        !contains_cjk(tok) && tok.chars().any(|c| c.is_ascii_alphanumeric())
                    })
                    .collect();
                if !ascii_tokens.is_empty() {
                    let ascii_query = ascii_tokens.join(" ");
                    let ascii_hits = self.search_entries(&ascii_query, is_modpack, 6);
                    let mut modrinth_slugs = Vec::new();
                    let mut curseforge_slugs = Vec::new();
                    for h in &ascii_hits {
                        if !h.modrinth_slug.is_empty() && !modrinth_slugs.contains(&h.modrinth_slug)
                        {
                            modrinth_slugs.push(h.modrinth_slug.clone());
                        }
                        if !h.curseforge_slug.is_empty()
                            && !curseforge_slugs.contains(&h.curseforge_slug)
                        {
                            curseforge_slugs.push(h.curseforge_slug.clone());
                        }
                    }
                    let matched_zh = ascii_hits
                        .first()
                        .map(|h| h.zh_name.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| q.to_string());
                    return Some(TranslatedSearchQuery {
                        english_query: ascii_query,
                        matched_zh_name: matched_zh,
                        modrinth_slugs,
                        curseforge_slugs,
                    });
                }
            }
            return None;
        }

        // Only rewrite non-CJK queries when there is an EXACT abbreviation match (e.g. "IC2", "GTNH",
        // including multi-abbreviation entries separated by `;` or `/`)
        if !has_cjk {
            let top = hits[0];
            let matches_exact_abbr = top.abbr.eq_ignore_ascii_case(q)
                || top
                    .abbr
                    .split([';', '/', '|', '、', ','])
                    .map(str::trim)
                    .any(|part| !part.is_empty() && part.eq_ignore_ascii_case(q));
            if !matches_exact_abbr {
                return None;
            }
        }

        let top = hits[0];
        let mut modrinth_slugs = Vec::new();
        let mut curseforge_slugs = Vec::new();
        for h in &hits {
            if !h.modrinth_slug.is_empty() && !modrinth_slugs.contains(&h.modrinth_slug) {
                modrinth_slugs.push(h.modrinth_slug.clone());
            }
            if !h.curseforge_slug.is_empty() && !curseforge_slugs.contains(&h.curseforge_slug) {
                curseforge_slugs.push(h.curseforge_slug.clone());
            }
        }

        let english_query = top.preferred_english_query().to_string();
        if english_query.is_empty() {
            return None;
        }

        Some(TranslatedSearchQuery {
            english_query,
            matched_zh_name: top.zh_name.clone(),
            modrinth_slugs,
            curseforge_slugs,
        })
    }
}

#[derive(Debug, Clone)]
pub struct TranslatedSearchQuery {
    pub english_query: String,
    pub matched_zh_name: String,
    pub modrinth_slugs: Vec<String>,
    pub curseforge_slugs: Vec<String>,
}

pub fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c as u32,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
        )
    })
}

fn normalize_compact_key(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// For mixed CJK+ASCII queries on ResourcePacks/ShaderPacks (where the MCMOD mod dictionary
/// should NOT rewrite Chinese terms into unrelated Mod names), extracts only the ASCII tokens
/// (e.g. `"光影 Complementary"` -> `Some("Complementary")`).
pub fn extract_ascii_query_tokens(raw: &str) -> Option<String> {
    let q = raw.trim();
    if !contains_cjk(q) {
        return None;
    }
    let ascii_tokens: Vec<&str> = q
        .split_whitespace()
        .filter(|tok| !contains_cjk(tok) && tok.chars().any(|c| c.is_ascii_alphanumeric()))
        .collect();
    if ascii_tokens.is_empty() {
        None
    } else {
        Some(ascii_tokens.join(" "))
    }
}

/// Decodes HMCL's custom CSV escape sequences (`\c` -> `,`, `\n`, `\r`, `\t`, `\0`, `\\`, `\uXXXX`).
pub fn decode_hmcl_csv_field(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('c') => out.push(','),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('u') => {
                let mut hex_buf = String::with_capacity(4);
                for _ in 0..4 {
                    if let Some(hc) = chars.next() {
                        hex_buf.push(hc);
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex_buf, 16)
                    && let Some(decoded) = char::from_u32(code)
                {
                    out.push(decoded);
                } else {
                    out.push_str("\\u");
                    out.push_str(&hex_buf);
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}
