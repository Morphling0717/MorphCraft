use std::collections::HashMap;

const MAX_ANNOTATION_RECURSION_DEPTH: usize = 16;

/// Extracted metadata hints from a single JVM `.class` file (zero external bytecode dependencies).
#[derive(Debug, Clone, Default)]
pub struct ClassModHints {
    pub major_version: u32,
    pub mod_id: Option<String>,
    pub mod_name: Option<String>,
    pub mod_version: Option<String>,
    pub optifine_mc_version: Option<String>,
    pub optifine_edition: Option<String>,
    pub optifine_release: Option<String>,
    pub used_forge_package: bool,
}

/// Reads the JVM bytecode major version (`52`=Java 8, `61`=Java 17, `65`=Java 21) from an 8-byte prefix.
#[inline]
pub fn read_class_major_version(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 8 || bytes[0..4] != [0xCA, 0xFE, 0xBA, 0xBE] {
        return None;
    }
    let major = u16::from_be_bytes([bytes[6], bytes[7]]);
    (45..=90).contains(&major).then_some(u32::from(major))
}

/// Pure-Rust JVM ClassFile (§4.1, §4.4, §4.7.16) parser covering Java 6 ~ Java 25+ constant pool
/// tags (`Long`/`Double` 2-slot skip, `Module`, `Package`, `Dynamic`), `ConstantValue` fields
/// (OptiFine `Config.class`), and `@Mod` `RuntimeVisibleAnnotations` / `RuntimeInvisibleAnnotations`.
pub fn parse_class_mod_hints(bytes: &[u8]) -> Option<ClassModHints> {
    let mut cur = Cur::new(bytes);
    if cur.u32()? != 0xCAFE_BABE {
        return None;
    }
    let _minor = cur.u16()?;
    let major = cur.u16()?;
    let mut hints = ClassModHints {
        major_version: u32::from(major),
        ..Default::default()
    };

    let cp_count = cur.u16()? as usize;
    let mut utf8s: HashMap<u16, String> = HashMap::new();
    let mut string_refs: HashMap<u16, u16> = HashMap::new();

    let mut idx = 1usize;
    while idx < cp_count {
        let tag = cur.u8()?;
        match tag {
            1 => {
                let len = cur.u16()? as usize;
                let s = String::from_utf8_lossy(cur.bytes(len)?).into_owned();
                if s.contains("net/minecraftforge/") || s.contains("cpw/mods/fml/") {
                    hints.used_forge_package = true;
                }
                utf8s.insert(idx as u16, s);
            }
            3 | 4 => cur.skip(4)?,
            5 | 6 => {
                // CONSTANT_Long / CONSTANT_Double occupy 2 constant pool slots
                cur.skip(8)?;
                idx += 1;
            }
            7 | 16 | 19 | 20 => cur.skip(2)?,
            8 => {
                let utf8_i = cur.u16()?;
                string_refs.insert(idx as u16, utf8_i);
            }
            9..=12 | 17 | 18 => cur.skip(4)?,
            15 => cur.skip(3)?,
            _ => return Some(hints),
        }
        idx += 1;
    }

    // access_flags, this_class, super_class
    cur.skip(6)?;
    let interfaces_count = cur.u16()? as usize;
    cur.skip(interfaces_count * 2)?;

    // Fields: extract ConstantValue String constants (OptiFine Config.class & legacy MODID constants)
    let fields_count = cur.u16()? as usize;
    let mut field_consts: HashMap<String, String> = HashMap::new();
    for _ in 0..fields_count {
        cur.skip(2)?; // access_flags
        let name_i = cur.u16()?;
        cur.skip(2)?; // descriptor_index
        let attrs_count = cur.u16()? as usize;
        let fname = utf8s.get(&name_i).cloned().unwrap_or_default();
        for _ in 0..attrs_count {
            let attr_name_i = cur.u16()?;
            let attr_len = cur.u32()? as usize;
            if utf8s.get(&attr_name_i).map(String::as_str) == Some("ConstantValue") && attr_len == 2
            {
                let val_i = cur.u16()?;
                if let Some(&u_i) = string_refs.get(&val_i)
                    && let Some(v) = utf8s.get(&u_i)
                {
                    field_consts.insert(fname.clone(), v.clone());
                }
            } else {
                cur.skip(attr_len)?;
            }
        }
    }

    if let (Some(mc), Some(ed), Some(rel)) = (
        field_consts.get("MC_VERSION"),
        field_consts.get("OF_EDITION"),
        field_consts.get("OF_RELEASE"),
    ) {
        hints.optifine_mc_version = Some(mc.clone());
        hints.optifine_edition = Some(ed.clone());
        hints.optifine_release = Some(rel.clone());
    }

    // Skip methods table
    let methods_count = cur.u16()? as usize;
    for _ in 0..methods_count {
        cur.skip(6)?; // access, name, descriptor
        let attrs_count = cur.u16()? as usize;
        for _ in 0..attrs_count {
            cur.skip(2)?; // attr_name
            let attr_len = cur.u32()? as usize;
            cur.skip(attr_len)?;
        }
    }

    // Class attributes: inspect RuntimeVisibleAnnotations & RuntimeInvisibleAnnotations for @Mod
    let class_attrs = cur.u16()? as usize;
    for _ in 0..class_attrs {
        let attr_name_i = cur.u16()?;
        let attr_len = cur.u32()? as usize;
        let attr_bytes = cur.bytes(attr_len)?;
        let attr_name = utf8s.get(&attr_name_i).map(String::as_str);
        if matches!(
            attr_name,
            Some("RuntimeVisibleAnnotations" | "RuntimeInvisibleAnnotations")
        ) {
            parse_annotations_attr(attr_bytes, &utf8s, &mut hints);
        }
    }

    Some(hints)
}

fn parse_annotations_attr(
    attr_bytes: &[u8],
    utf8s: &HashMap<u16, String>,
    hints: &mut ClassModHints,
) {
    let mut cur = Cur::new(attr_bytes);
    let Some(num_annos) = cur.u16() else {
        return;
    };
    for _ in 0..num_annos {
        let Some(type_i) = cur.u16() else {
            return;
        };
        let Some(num_pairs) = cur.u16() else {
            return;
        };
        let desc = utf8s.get(&type_i).map(String::as_str).unwrap_or("");
        let is_forge_mod_anno = matches!(
            desc,
            "Lnet/minecraftforge/fml/common/Mod;"
                | "Lcpw/mods/fml/common/Mod;"
                | "Lnet/neoforged/fml/common/Mod;"
        );

        for _ in 0..num_pairs {
            let Some(elem_name_i) = cur.u16() else {
                return;
            };
            let elem_name = utf8s.get(&elem_name_i).map(String::as_str).unwrap_or("");
            let Some(val) = read_element_value(&mut cur, utf8s, 0) else {
                return;
            };
            if is_forge_mod_anno && let Some(s) = val {
                match elem_name {
                    "modid" | "value" if hints.mod_id.is_none() => hints.mod_id = Some(s),
                    "name" if hints.mod_name.is_none() => hints.mod_name = Some(s),
                    "version" if hints.mod_version.is_none() => hints.mod_version = Some(s),
                    _ => {}
                }
            }
        }
    }
}

fn read_element_value(
    cur: &mut Cur<'_>,
    utf8s: &HashMap<u16, String>,
    depth: usize,
) -> Option<Option<String>> {
    if depth > MAX_ANNOTATION_RECURSION_DEPTH {
        return None;
    }
    let tag = cur.u8()?;
    match tag {
        b's' => {
            let idx = cur.u16()?;
            Some(utf8s.get(&idx).cloned())
        }
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' | b'c' => {
            cur.skip(2)?;
            Some(None)
        }
        b'e' => {
            cur.skip(4)?;
            Some(None)
        }
        b'@' => {
            cur.skip(2)?;
            let pairs = cur.u16()?;
            for _ in 0..pairs {
                cur.skip(2)?;
                let _ = read_element_value(cur, utf8s, depth + 1)?;
            }
            Some(None)
        }
        b'[' => {
            let count = cur.u16()?;
            for _ in 0..count {
                let _ = read_element_value(cur, utf8s, depth + 1)?;
            }
            Some(None)
        }
        _ => None,
    }
}

struct Cur<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cur<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        if end > self.data.len() {
            return None;
        }
        let s = &self.data[self.pos..end];
        self.pos = end;
        Some(s)
    }

    fn skip(&mut self, len: usize) -> Option<()> {
        let _ = self.bytes(len)?;
        Some(())
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.bytes(2)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.bytes(4)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_forge_mod_annotation_and_major_version_from_synthetic_class() {
        let mut b = Vec::new();
        b.extend_from_slice(&0xCAFE_BABEu32.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes()); // minor
        b.extend_from_slice(&61u16.to_be_bytes()); // Java 17

        let utf8s = [
            "RuntimeVisibleAnnotations",           // 1
            "Lnet/minecraftforge/fml/common/Mod;", // 2
            "modid",                               // 3
            "legacy_forge_mod",                    // 4
            "name",                                // 5
            "Legacy Forge Mod",                    // 6
            "version",                             // 7
            "1.4.2",                               // 8
        ];
        // cp_count = 9 (1..=8)
        b.extend_from_slice(&9u16.to_be_bytes());
        for s in utf8s {
            b.push(1);
            b.extend_from_slice(&(s.len() as u16).to_be_bytes());
            b.extend_from_slice(s.as_bytes());
        }
        b.extend_from_slice(&[0u8; 6]); // access, this, super
        b.extend_from_slice(&0u16.to_be_bytes()); // interfaces
        b.extend_from_slice(&0u16.to_be_bytes()); // fields
        b.extend_from_slice(&0u16.to_be_bytes()); // methods

        // 1 class attribute: RuntimeVisibleAnnotations
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&1u16.to_be_bytes()); // attr name = 1
        let mut attr = Vec::new();
        attr.extend_from_slice(&1u16.to_be_bytes()); // 1 annotation
        attr.extend_from_slice(&2u16.to_be_bytes()); // @Mod
        attr.extend_from_slice(&3u16.to_be_bytes()); // 3 pairs
        for (k, v) in [(3u16, 4u16), (5, 6), (7, 8)] {
            attr.extend_from_slice(&k.to_be_bytes());
            attr.push(b's');
            attr.extend_from_slice(&v.to_be_bytes());
        }
        b.extend_from_slice(&(attr.len() as u32).to_be_bytes());
        b.extend_from_slice(&attr);

        let hints = parse_class_mod_hints(&b).expect("parse hints");
        assert_eq!(hints.major_version, 61);
        assert!(hints.used_forge_package);
        assert_eq!(hints.mod_id.as_deref(), Some("legacy_forge_mod"));
        assert_eq!(hints.mod_name.as_deref(), Some("Legacy Forge Mod"));
        assert_eq!(hints.mod_version.as_deref(), Some("1.4.2"));
    }

    #[test]
    fn deeply_nested_jvm_class_annotations_bail_out_without_stack_overflow() {
        let mut b = Vec::new();
        b.extend_from_slice(&0xCAFE_BABEu32.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&65u16.to_be_bytes()); // Java 21

        let utf8s = ["RuntimeVisibleAnnotations", "Levil/Nested;", "x"];
        b.extend_from_slice(&4u16.to_be_bytes());
        for s in utf8s {
            b.push(1);
            b.extend_from_slice(&(s.len() as u16).to_be_bytes());
            b.extend_from_slice(s.as_bytes());
        }
        b.extend_from_slice(&[0u8; 6]);
        b.extend_from_slice(&0u16.to_be_bytes()); // interfaces
        b.extend_from_slice(&0u16.to_be_bytes()); // fields
        b.extend_from_slice(&0u16.to_be_bytes()); // methods

        // Craft 2,000 nested array element_values `[` -> would overflow stack without depth cap!
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&1u16.to_be_bytes());
        let mut attr = Vec::new();
        attr.extend_from_slice(&1u16.to_be_bytes()); // 1 annotation
        attr.extend_from_slice(&2u16.to_be_bytes()); // type
        attr.extend_from_slice(&1u16.to_be_bytes()); // 1 pair
        attr.extend_from_slice(&3u16.to_be_bytes()); // name = "x"
        for _ in 0..2_000 {
            attr.push(b'[');
            attr.extend_from_slice(&1u16.to_be_bytes());
        }
        attr.push(b'I');
        attr.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&(attr.len() as u32).to_be_bytes());
        b.extend_from_slice(&attr);

        let hints = parse_class_mod_hints(&b).expect("must return cleanly without stack overflow");
        assert_eq!(hints.major_version, 65);
        assert!(hints.mod_id.is_none());
    }
}
