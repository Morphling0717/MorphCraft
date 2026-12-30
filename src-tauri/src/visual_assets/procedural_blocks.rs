use std::io::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use flate2::Compression;
use flate2::write::ZlibEncoder;

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

const BAYER_4X4: [[i16; 4]; 4] = [
    [-12, 4, -8, 8],
    [12, -4, 16, 0],
    [-6, 10, -10, 6],
    [14, -2, 10, -6],
];

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Clean-room dependency-light RGBA PNG encoder for 16x16 / 16x64 / 64x64 pixel fallback assets.
pub fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let expected = (width as usize) * (height as usize) * 4;
    assert_eq!(rgba.len(), expected, "RGBA buffer length mismatch");

    let mut raw_scanlines = Vec::with_capacity(expected + height as usize);
    let row_bytes = (width as usize) * 4;
    for y in 0..(height as usize) {
        raw_scanlines.push(0u8); // Filter type 0 (None)
        let start = y * row_bytes;
        raw_scanlines.extend_from_slice(&rgba[start..start + row_bytes]);
    }

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(&raw_scanlines)
        .expect("zlib compress in-memory scanlines");
    let compressed = encoder.finish().expect("finish zlib stream");

    let mut png = Vec::with_capacity(64 + compressed.len());
    png.extend_from_slice(&PNG_SIGNATURE);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // 8-bit depth
    ihdr[9] = 6; // RGBA color type
    write_png_chunk(&mut png, *b"IHDR", &ihdr);
    write_png_chunk(&mut png, *b"IDAT", &compressed);
    write_png_chunk(&mut png, *b"IEND", &[]);
    png
}

pub fn encode_rgba_png_data_url(width: u32, height: u32, rgba: &[u8]) -> String {
    let png = encode_rgba_png(width, height, rgba);
    format!("data:image/png;base64,{}", BASE64_STD.encode(png))
}

fn clamp_u8(v: i16) -> u8 {
    v.clamp(0, 255) as u8
}

fn pixel_hash(seed: u32, x: u32, y: u32) -> i16 {
    let mut h = seed ^ x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA6B);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    ((h & 0x1F) as i16) - 16
}

/// Generates a clean-room procedural 16x16 (or 16x64 animated 4-frame strip) pixel block PNG
/// when no local Minecraft `client.jar` or `resourcepack` provides the texture yet.
/// Returns `(data_url, frame_time_ticks)`.
pub fn generate_procedural_block_texture(block_id: &str) -> (String, u64) {
    match block_id {
        "lava_still" => {
            let frames = 4u32;
            let mut buf = vec![0u8; (16 * 16 * frames * 4) as usize];
            for f in 0..frames {
                for y in 0..16u32 {
                    for x in 0..16u32 {
                        let wave = ((x + y * 2 + f * 4) % 16) as i16;
                        let glow = if wave < 5 {
                            28
                        } else if wave < 10 {
                            0
                        } else {
                            -26
                        };
                        let dither = BAYER_4X4[(y & 3) as usize][(x & 3) as usize];
                        let idx = (((f * 16 + y) * 16 + x) * 4) as usize;
                        buf[idx] = clamp_u8(232 + glow + dither / 2);
                        buf[idx + 1] = clamp_u8(108 + glow * 2 + dither);
                        buf[idx + 2] = clamp_u8(20 + glow / 2);
                        buf[idx + 3] = 255;
                    }
                }
            }
            (encode_rgba_png_data_url(16, 16 * frames, &buf), 4)
        }
        "nether_portal" | "portal" => {
            let frames = 4u32;
            let mut buf = vec![0u8; (16 * 16 * frames * 4) as usize];
            for f in 0..frames {
                for y in 0..16u32 {
                    for x in 0..16u32 {
                        let dx = (x as i16) - 8;
                        let dy = (y as i16) - 8;
                        let swirl = ((dx * dx + dy * dy + (f as i16) * 11) % 29) - 14;
                        let idx = (((f * 16 + y) * 16 + x) * 4) as usize;
                        buf[idx] = clamp_u8(146 + swirl * 3);
                        buf[idx + 1] = clamp_u8(48 + swirl * 2);
                        buf[idx + 2] = clamp_u8(236 + swirl * 2);
                        buf[idx + 3] = 228;
                    }
                }
            }
            (encode_rgba_png_data_url(16, 16 * frames, &buf), 3)
        }
        _ => {
            let (base_rgb, accent_rgb, alpha, mortar_grid, seed): (
                [i16; 3],
                [i16; 3],
                u8,
                bool,
                u32,
            ) = match block_id {
                "deepslate_tiles" | "deepslate_bricks" => {
                    ([44, 46, 54], [28, 30, 36], 255, true, 0x101)
                }
                "chiseled_deepslate" => ([54, 57, 66], [82, 86, 98], 255, true, 0x102),
                "obsidian" => ([24, 18, 36], [52, 34, 78], 255, false, 0x103),
                "crying_obsidian" => ([30, 20, 48], [148, 72, 245], 255, false, 0x104),
                "oxidized_cut_copper" => ([74, 152, 134], [52, 118, 104], 255, true, 0x105),
                "copper_bulb_lit" => ([226, 158, 72], [252, 224, 146], 255, true, 0x106),
                "tuff_bricks" => ([98, 102, 94], [74, 78, 72], 255, true, 0x107),
                "amethyst_block" => ([136, 96, 198], [186, 146, 242], 255, false, 0x108),
                "calcite" => ([224, 226, 220], [196, 198, 190], 255, false, 0x109),
                "moss_block" => ([86, 124, 54], [68, 102, 40], 255, false, 0x10A),
                "grass_block_top" => ([94, 156, 62], [76, 134, 48], 255, false, 0x10B),
                "grass_block_side" => ([124, 90, 60], [94, 156, 62], 255, false, 0x10C),
                "dirt" => ([122, 88, 58], [98, 68, 44], 255, false, 0x10D),
                "stone" => ([124, 124, 128], [102, 102, 106], 255, false, 0x10E),
                "emerald_block" => ([36, 196, 112], [96, 242, 164], 255, true, 0x10F),
                "gold_block" => ([236, 188, 56], [252, 228, 118], 255, true, 0x110),
                "iron_block" => ([214, 216, 220], [180, 184, 190], 255, true, 0x111),
                "oak_planks" => ([162, 130, 78], [134, 104, 58], 255, true, 0x112),
                "crafting_table_top" => ([146, 108, 62], [92, 64, 36], 255, true, 0x118),
                "crafting_table_front" => ([138, 102, 58], [186, 184, 178], 255, true, 0x119),
                "crafting_table_side" => ([132, 98, 56], [78, 56, 34], 255, true, 0x11A),
                "oak_log" => ([96, 74, 44], [72, 54, 32], 255, false, 0x11B),
                "oak_log_top" => ([158, 128, 78], [96, 74, 44], 255, true, 0x11C),
                "stone_bricks" => ([122, 122, 126], [94, 94, 98], 255, true, 0x11D),
                "cobblestone" => ([112, 112, 116], [84, 84, 88], 255, true, 0x11E),
                "redstone_lamp_on" => ([234, 176, 84], [254, 236, 158], 255, true, 0x11F),
                "cartography_table_top" => ([142, 110, 68], [218, 206, 178], 255, true, 0x113),
                "cartography_table_side1" => ([112, 82, 48], [168, 138, 92], 255, true, 0x114),
                "chiseled_bookshelf_occupied" => ([126, 96, 56], [62, 148, 132], 255, true, 0x115),
                "basalt_side" => ([68, 68, 74], [44, 44, 50], 255, false, 0x116),
                "tinted_glass" => ([48, 40, 58], [116, 104, 132], 148, true, 0x117),
                _ => ([64, 68, 76], [90, 96, 106], 255, true, 0x1FF),
            };

            let mut buf = vec![0u8; 16 * 16 * 4];
            for y in 0..16u32 {
                for x in 0..16u32 {
                    let is_grass_cap = block_id == "grass_block_side" && y < 4;
                    let is_mortar = mortar_grid && (y % 8 == 0 || ((x + (y / 8) * 4) % 8 == 0));
                    let is_vein = (block_id == "crying_obsidian"
                        || block_id == "copper_bulb_lit"
                        || block_id == "redstone_lamp_on"
                        || block_id == "crafting_table_top"
                        || block_id == "crafting_table_front"
                        || block_id == "chiseled_bookshelf_occupied"
                        || block_id == "cartography_table_top")
                        && ((3..=12).contains(&x)
                            && (3..=12).contains(&y)
                            && ((x + y) % 3 == 0 || (x > 5 && x < 10 && y > 5 && y < 10)));

                    let src = if is_grass_cap || is_vein {
                        accent_rgb
                    } else if is_mortar {
                        [base_rgb[0] - 18, base_rgb[1] - 18, base_rgb[2] - 18]
                    } else {
                        base_rgb
                    };

                    let noise = pixel_hash(seed, x, y) / 2
                        + BAYER_4X4[(y & 3) as usize][(x & 3) as usize] / 2;
                    let idx = ((y * 16 + x) * 4) as usize;
                    buf[idx] = clamp_u8(src[0] + noise);
                    buf[idx + 1] = clamp_u8(src[1] + noise);
                    buf[idx + 2] = clamp_u8(src[2] + noise);
                    buf[idx + 3] =
                        if block_id == "tinted_glass" && x > 1 && x < 14 && y > 1 && y < 14 {
                            92
                        } else {
                            alpha
                        };
                }
            }
            (encode_rgba_png_data_url(16, 16, &buf), 0)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_uv_rect(
    rgba: &mut [u8],
    seed: u32,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    rgb: [i16; 3],
    noise_div: i16,
    alpha: u8,
) {
    for dy in 0..h {
        for dx in 0..w {
            let x = x0 + dx;
            let y = y0 + dy;
            if x >= 64 || y >= 64 {
                continue;
            }
            let n = if noise_div > 0 {
                pixel_hash(seed, x, y) / noise_div
            } else {
                0
            };
            let idx = ((y * 64 + x) * 4) as usize;
            rgba[idx] = clamp_u8(rgb[0] + n);
            rgba[idx + 1] = clamp_u8(rgb[1] + n);
            rgba[idx + 2] = clamp_u8(rgb[2] + n);
            rgba[idx + 3] = alpha;
        }
    }
}

/// Paints all 6 faces of a standard 64x64 Minecraft cuboid UV net `(u, v, w, h, d)`.
#[allow(clippy::too_many_arguments)]
fn paint_mc_cuboid_uv(
    rgba: &mut [u8],
    seed: u32,
    u: u32,
    v: u32,
    w: u32,
    h: u32,
    d: u32,
    base: [i16; 3],
) {
    let top = [base[0] + 10, base[1] + 10, base[2] + 10];
    let bottom = [base[0] - 20, base[1] - 20, base[2] - 20];
    let side = [base[0] - 8, base[1] - 8, base[2] - 8];
    let back = [base[0] - 12, base[1] - 12, base[2] - 12];
    // Top & Bottom caps
    fill_uv_rect(rgba, seed, u + d, v, w, d, top, 3, 255);
    fill_uv_rect(rgba, seed, u + d + w, v, w, d, bottom, 3, 255);
    // Right, Front, Left, Back strips
    fill_uv_rect(rgba, seed, u, v + d, d, h, side, 3, 255);
    fill_uv_rect(rgba, seed, u + d, v + d, w, h, base, 3, 255);
    fill_uv_rect(rgba, seed, u + d + w, v + d, d, h, side, 3, 255);
    fill_uv_rect(rgba, seed, u + d * 2 + w, v + d, w, h, back, 3, 255);
}

/// Generates a complete, clean-room 64x64 Minecraft dual-layer full-body skin PNG (Head, Hat,
/// Torso, Jacket trim, Arms/Sleeves in either Classic 4px or Slim 3px UV layout, Legs & Boots).
pub fn generate_procedural_skin_data_url(seed_text: &str, slim_alex: bool) -> String {
    let mut seed = 0x811C_9DC5u32;
    for b in seed_text.bytes() {
        seed ^= u32::from(b);
        seed = seed.wrapping_mul(0x0100_0193);
    }

    let mut rgba = vec![0u8; 64 * 64 * 4];
    let skin = if slim_alex {
        [236i16, 194, 162]
    } else {
        [188i16, 140, 108]
    };
    let hair = if slim_alex {
        [196i16, 112, 54]
    } else {
        [62i16, 44, 34]
    };
    let eye: [i16; 3] = if slim_alex {
        [52, 148, 86]
    } else {
        [68, 92, 196]
    };
    let shirt = if slim_alex {
        [104i16, 152, 74]
    } else {
        [26i16, 166, 174]
    };
    let pants = if slim_alex {
        [108i16, 82, 58]
    } else {
        [58i16, 62, 142]
    };
    let boots = if slim_alex {
        [72i16, 56, 44]
    } else {
        [86i16, 88, 94]
    };

    let put = |buf: &mut [u8], x: u32, y: u32, c: [i16; 3], a: u8| {
        let idx = ((y * 64 + x) * 4) as usize;
        buf[idx] = clamp_u8(c[0]);
        buf[idx + 1] = clamp_u8(c[1]);
        buf[idx + 2] = clamp_u8(c[2]);
        buf[idx + 3] = a;
    };

    // 1. Head (0, 0, 8, 8, 8)
    paint_mc_cuboid_uv(&mut rgba, seed, 0, 0, 8, 8, 8, skin);
    // Hair top, back, and sides
    fill_uv_rect(&mut rgba, seed, 8, 0, 8, 8, hair, 3, 255);
    fill_uv_rect(&mut rgba, seed, 8, 8, 8, 2, hair, 3, 255);
    fill_uv_rect(&mut rgba, seed, 0, 8, 8, 4, hair, 3, 255);
    fill_uv_rect(&mut rgba, seed, 16, 8, 8, 4, hair, 3, 255);
    fill_uv_rect(&mut rgba, seed, 24, 8, 8, 7, hair, 3, 255);
    // Eyes & expression on front face (8..16, 8..16)
    put(&mut rgba, 9, 12, [246, 246, 250], 255);
    put(&mut rgba, 10, 12, eye, 255);
    put(&mut rgba, 13, 12, eye, 255);
    put(&mut rgba, 14, 12, [246, 246, 250], 255);
    let mouth = if slim_alex {
        [198, 134, 118]
    } else {
        [124, 84, 64]
    };
    put(&mut rgba, 11, 14, mouth, 255);
    put(&mut rgba, 12, 14, mouth, 255);

    // Outer Hat bangs / hair volume (32, 0, 8, 8, 8)
    fill_uv_rect(
        &mut rgba,
        seed,
        40,
        8,
        8,
        2,
        [hair[0] + 10, hair[1] + 8, hair[2] + 6],
        3,
        245,
    );
    if slim_alex {
        // Alex shoulder hair lock on front-left hat layer
        fill_uv_rect(&mut rgba, seed, 45, 10, 3, 6, hair, 3, 245);
    }

    // 2. Torso (16, 16, 8, 12, 4) + Outer Jacket Belt Trim (16, 32, 8, 12, 4)
    paint_mc_cuboid_uv(&mut rgba, seed, 16, 16, 8, 12, 4, shirt);
    // Neck V-collar skin peek
    put(&mut rgba, 23, 20, skin, 255);
    put(&mut rgba, 24, 20, skin, 255);
    // Belt / hem on bottom of torso + outer jacket layer
    let belt = [74, 52, 36];
    fill_uv_rect(&mut rgba, seed, 16, 30, 24, 2, belt, 4, 255);
    fill_uv_rect(&mut rgba, seed, 20, 45, 8, 2, belt, 0, 230);
    put(&mut rgba, 23, 45, [226, 192, 84], 245);
    put(&mut rgba, 24, 45, [226, 192, 84], 245);

    // 3. Right Arm (40, 16, arm_w, 12, 4) & Left Arm (32, 48, arm_w, 12, 4)
    let arm_w = if slim_alex { 3 } else { 4 };
    for &(au, av) in &[(40u32, 16u32), (32u32, 48u32)] {
        paint_mc_cuboid_uv(&mut rgba, seed, au, av, arm_w, 12, 4, skin);
        // Short sleeve covering top cap & upper 4 rows
        fill_uv_rect(&mut rgba, seed, au + 4, av, arm_w, 4, shirt, 3, 255);
        fill_uv_rect(&mut rgba, seed, au, av + 4, 8 + arm_w * 2, 4, shirt, 3, 255);
    }

    // 4. Right Leg (0, 16, 4, 12, 4) & Left Leg (16, 48, 4, 12, 4)
    for &(lu, lv) in &[(0u32, 16u32), (16u32, 48u32)] {
        paint_mc_cuboid_uv(&mut rgba, seed, lu, lv, 4, 12, 4, pants);
        // Boots on lower 3 rows + sole cap
        fill_uv_rect(&mut rgba, seed, lu, lv + 13, 16, 3, boots, 3, 255);
        fill_uv_rect(
            &mut rgba,
            seed,
            lu + 8,
            lv,
            4,
            4,
            [boots[0] - 18, boots[1] - 18, boots[2] - 18],
            3,
            255,
        );
    }

    encode_rgba_png_data_url(64, 64, &rgba)
}
