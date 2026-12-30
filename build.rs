use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    // Generate a Win32 .res resource containing the multi-size icon (16, 32, 48, 64 px)
    // and standard VS_VERSION_INFO metadata so Explorer, Task Manager, taskbar, tray,
    // and file Properties all display native icon + version details.
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let res_path = out_dir.join("ow-switch.res");
    let res_bytes = build_app_res(&[16, 32, 48, 64]);
    fs::write(&res_path, res_bytes).expect("failed to write ow-switch.res");

    // Link the `ow-switch` binary without the MSVC C runtime (zero ucrtbase/vcruntime140 DLLs).
    // Unit tests live in the library target and continue linking std normally.
    println!("cargo:rustc-link-arg-bin=ow-switch={}", res_path.display());
    println!("cargo:rustc-link-arg-bin=ow-switch=/NODEFAULTLIB");
    println!("cargo:rustc-link-arg-bin=ow-switch=/ENTRY:WinMainCRTStartup");
    println!("cargo:rustc-link-arg-bin=ow-switch=/SUBSYSTEM:WINDOWS");
    println!("cargo:rustc-link-arg-bin=ow-switch=/OPT:REF");
    println!("cargo:rustc-link-arg-bin=ow-switch=/OPT:ICF");
}

/// Build a standard 32-bit Windows binary `.res` file containing `RT_ICON` entries,
/// primary `RT_GROUP_ICON` (ID 1), and `RT_VERSION` (`VS_VERSION_INFO`, ID 1).
fn build_app_res(sizes: &[u32]) -> Vec<u8> {
    let mut res = Vec::new();

    // Required 32-byte empty header marking this as a 32-bit .res file.
    write_res_header(&mut res, 0, 0, 0, 0, 0);

    let mut dibs: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for (idx, &size) in sizes.iter().enumerate() {
        let dib = render_icon_dib(size);
        let icon_id = (idx + 1) as u16;
        // RT_ICON = 3
        write_res_record(&mut res, 3, icon_id, &dib);
        dibs.push((size, dib));
    }

    // Build RT_GROUP_ICON (type = 14, ordinal ID = 1)
    let mut grp = Vec::with_capacity(6 + dibs.len() * 14);
    grp.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    grp.extend_from_slice(&1u16.to_le_bytes()); // ResType = ICON
    grp.extend_from_slice(&(dibs.len() as u16).to_le_bytes()); // ResCount

    for (idx, (size, dib)) in dibs.iter().enumerate() {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        grp.push(dim); // bWidth
        grp.push(dim); // bHeight
        grp.push(0); // bColorCount
        grp.push(0); // bReserved
        grp.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        grp.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        grp.extend_from_slice(&(dib.len() as u32).to_le_bytes()); // dwBytesInRes
        grp.extend_from_slice(&((idx + 1) as u16).to_le_bytes()); // nID
    }
    write_res_record(&mut res, 14, 1, &grp);

    // Build RT_VERSION (type = 16, ordinal ID = 1) using Cargo.toml version
    let major: u16 = env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap_or(0);
    let minor: u16 = env!("CARGO_PKG_VERSION_MINOR").parse().unwrap_or(1);
    let patch: u16 = env!("CARGO_PKG_VERSION_PATCH").parse().unwrap_or(0);
    let ver = build_version_info_block(major, minor, patch, 0);
    write_res_record(&mut res, 16, 1, &ver);

    res
}

fn pad4(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn push_utf16_nul(buf: &mut Vec<u8>, s: &str) {
    for unit in s.encode_utf16() {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
}

fn build_ver_node(key: &str, w_type: u16, value_len: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
    out.extend_from_slice(&value_len.to_le_bytes());
    out.extend_from_slice(&w_type.to_le_bytes());
    push_utf16_nul(&mut out, key);
    if !value.is_empty() {
        pad4(&mut out);
        out.extend_from_slice(value);
    }
    for child in children {
        pad4(&mut out);
        out.extend_from_slice(child);
    }
    let len = out.len() as u16;
    out[0..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn build_ver_string(key: &str, val: &str) -> Vec<u8> {
    let mut val_bytes = Vec::new();
    push_utf16_nul(&mut val_bytes, val);
    let char_count = (val_bytes.len() / 2) as u16;
    build_ver_node(key, 1, char_count, &val_bytes, &[])
}

fn build_version_info_block(major: u16, minor: u16, patch: u16, build: u16) -> Vec<u8> {
    let ver_ms = ((major as u32) << 16) | (minor as u32);
    let ver_ls = ((patch as u32) << 16) | (build as u32);
    let ver_str = format!("{major}.{minor}.{patch}");
    let ver_quad = format!("{major}.{minor}.{patch}.{build}");

    // VS_FIXEDFILEINFO (52 bytes)
    let mut ffi = Vec::with_capacity(52);
    ffi.extend_from_slice(&0xFEEF_04BDu32.to_le_bytes()); // dwSignature
    ffi.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // dwStrucVersion
    ffi.extend_from_slice(&ver_ms.to_le_bytes()); // dwFileVersionMS
    ffi.extend_from_slice(&ver_ls.to_le_bytes()); // dwFileVersionLS
    ffi.extend_from_slice(&ver_ms.to_le_bytes()); // dwProductVersionMS
    ffi.extend_from_slice(&ver_ls.to_le_bytes()); // dwProductVersionLS
    ffi.extend_from_slice(&0x0000_003Fu32.to_le_bytes()); // dwFileFlagsMask
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileFlags
    ffi.extend_from_slice(&0x0004_0004u32.to_le_bytes()); // dwFileOS = VOS_NT_WINDOWS32
    ffi.extend_from_slice(&0x0000_0001u32.to_le_bytes()); // dwFileType = VFT_APP
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileSubtype
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateMS
    ffi.extend_from_slice(&0u32.to_le_bytes()); // dwFileDateLS

    let strings = vec![
        build_ver_string("FileDescription", "Overwatch Account Switcher"),
        build_ver_string("FileVersion", &ver_quad),
        build_ver_string("InternalName", "ow-switch"),
        build_ver_string("LegalCopyright", "Copyright (c) 2026 imfriendly"),
        build_ver_string("OriginalFilename", "ow-switch.exe"),
        build_ver_string("ProductName", "ow-switch"),
        build_ver_string("ProductVersion", &ver_str),
    ];
    let str_table = build_ver_node("080904B0", 1, 0, &[], &strings);
    let str_file_info = build_ver_node("StringFileInfo", 1, 0, &[], &[str_table]);

    let mut trans = Vec::with_capacity(4);
    trans.extend_from_slice(&0x0809u16.to_le_bytes()); // en-GB (English - United Kingdom)
    trans.extend_from_slice(&0x04B0u16.to_le_bytes()); // Unicode (1200)
    let var_node = build_ver_node("Translation", 0, 4, &trans, &[]);
    let var_file_info = build_ver_node("VarFileInfo", 1, 0, &[], &[var_node]);

    build_ver_node(
        "VS_VERSION_INFO",
        0,
        ffi.len() as u16,
        &ffi,
        &[str_file_info, var_file_info],
    )
}

fn write_res_header(
    out: &mut Vec<u8>,
    data_size: u32,
    type_id: u16,
    name_id: u16,
    mem_flags: u16,
    lang_id: u16,
) {
    out.extend_from_slice(&data_size.to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // TYPE ordinal marker
    out.extend_from_slice(&type_id.to_le_bytes()); // TYPE id
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // NAME ordinal marker
    out.extend_from_slice(&name_id.to_le_bytes()); // NAME id
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&mem_flags.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&lang_id.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
}

fn write_res_record(out: &mut Vec<u8>, type_id: u16, name_id: u16, data: &[u8]) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
    // MOVEABLE (0x0010) | PURE (0x0020) | DISCARDABLE (0x1000) = 0x1030, en-GB = 0x0809
    write_res_header(out, data.len() as u32, type_id, name_id, 0x1030, 0x0809);
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// Render a crisp monochrome rounded-square swap-arrows icon as a 32-bit BGRA DIB + AND mask.
fn render_icon_dib(size: u32) -> Vec<u8> {
    let s = size as usize;
    let and_stride = s.div_ceil(32) * 4;
    let xor_len = s * s * 4;
    let and_len = and_stride * s;

    let mut out = Vec::with_capacity(40 + xor_len + and_len);

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    out.extend_from_slice(&((xor_len + and_len) as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // Render top-down RGBA first, then emit bottom-up BGRA XOR + 1-bpp AND mask.
    let mut pixels = vec![[0u8; 4]; s * s]; // [r, g, b, a]
    let sf = size as f32;
    let half = (sf - 1.0) * 0.5;
    let radius = sf * 0.22;
    let inner_half = half - radius;
    let border_w = (sf / 16.0).max(1.0);

    for y in 0..s {
        for x in 0..s {
            let dx = (x as f32 - half).abs();
            let dy = (y as f32 - half).abs();
            let cx = (dx - inner_half).max(0.0);
            let cy = (dy - inner_half).max(0.0);
            let dist = (cx * cx + cy * cy).sqrt() - radius;

            if dist > 0.5 {
                continue;
            }
            let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
            let is_border = dist > -border_w || x == 0 || y == 0 || x == s - 1 || y == s - 1;
            let (mut r, mut g, mut b) = if is_border {
                (56u8, 56u8, 66u8)
            } else {
                (22u8, 22u8, 26u8)
            };

            if is_arrow_pixel(x, y, s) {
                r = 240;
                g = 240;
                b = 244;
            }

            pixels[y * s + x] = [r, g, b, alpha];
        }
    }

    // Bottom-up 32-bit BGRA XOR bitmap
    for y in (0..s).rev() {
        for x in 0..s {
            let [r, g, b, a] = pixels[y * s + x];
            out.push(b);
            out.push(g);
            out.push(r);
            out.push(a);
        }
    }

    // Bottom-up 1-bpp AND mask (1 = transparent, 0 = opaque)
    for y in (0..s).rev() {
        let mut row = vec![0u8; and_stride];
        for x in 0..s {
            if pixels[y * s + x][3] < 128 {
                row[x / 8] |= 1 << (7 - (x % 8));
            }
        }
        out.extend_from_slice(&row);
    }

    out
}

/// Crisp geometric swap-arrows (`->` top, `<-` bottom) scaled cleanly to any icon size.
fn is_arrow_pixel(x: usize, y: usize, s: usize) -> bool {
    // Normalize to 32x32 virtual grid so 16, 32, 48, 64 all stay sharp and balanced.
    if s == 16 {
        let upper_bar = y == 6 && (3..=12).contains(&x);
        let upper_tip = (x == 10 && (y == 4 || y == 8)) || (x == 11 && (y == 5 || y == 7));
        let lower_bar = y == 10 && (3..=12).contains(&x);
        let lower_tip = (x == 5 && (y == 8 || y == 12)) || (x == 4 && (y == 9 || y == 11));
        return upper_bar || upper_tip || lower_bar || lower_tip;
    }

    let nx = (x as f32 + 0.5) * 32.0 / (s as f32);
    let ny = (y as f32 + 0.5) * 32.0 / (s as f32);

    // Upper right-pointing arrow: shaft at y in [10.8, 12.8], x in [7.0, 24.5], tip at (24.5, 11.8)
    let upper_bar = (10.8..=12.8).contains(&ny) && (7.0..=24.5).contains(&nx);
    let upper_tip = (19.5..=24.8).contains(&nx) && {
        let d = (ny - 11.8).abs();
        let target = 24.8 - nx;
        (d - target).abs() <= 1.2 && d <= 4.3
    };

    // Lower left-pointing arrow: shaft at y in [19.2, 21.2], x in [7.5, 25.0], tip at (7.5, 20.2)
    let lower_bar = (19.2..=21.2).contains(&ny) && (7.5..=25.0).contains(&nx);
    let lower_tip = (7.2..=12.5).contains(&nx) && {
        let d = (ny - 20.2).abs();
        let target = nx - 7.2;
        (d - target).abs() <= 1.2 && d <= 4.3
    };

    upper_bar || upper_tip || lower_bar || lower_tip
}
