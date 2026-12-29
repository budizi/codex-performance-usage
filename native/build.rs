use std::{env, fmt::Write, fs, path::PathBuf};

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

// VS_VERSION_INFO and its children have the same DWORD-aligned layout.
fn block(key: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let len = if text { value.len() / 2 } else { value.len() };
    let mut b = vec![0, 0];
    b.extend((len as u16).to_le_bytes());
    b.extend((text as u16).to_le_bytes());
    b.extend(utf16(key));
    for item in std::iter::once(value).chain(children.iter().map(Vec::as_slice)) {
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(item);
    }
    let size = u16::try_from(b.len()).unwrap();
    b[..2].copy_from_slice(&size.to_le_bytes());
    b
}
fn version_info() -> Vec<u8> {
    let version = env!("CARGO_PKG_VERSION");
    let pre = env!("CARGO_PKG_VERSION_PRE");
    let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u32>().unwrap();
    let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u32>().unwrap();
    let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u32>().unwrap();
    let build = pre
        .split('.')
        .next_back()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let hi = (major << 16) | minor;
    let lo = (patch << 16) | u32::from(build);
    let flags = if pre.is_empty() { 0 } else { 2 };
    let fixed: Vec<_> = [
        0xFEEF04BD, 0x10000, hi, lo, hi, lo, 0x3f, flags, 0x40004, 1, 0, 0, 0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    let fields = [
        ("ProductName", "Codex Performance & Usage"),
        ("FileDescription", "Codex Performance & Usage"),
        ("OriginalFilename", "CodexPerformanceUsage.exe"),
        ("ProductVersion", version),
        ("FileVersion", version),
    ]
    .map(|(k, v)| block(k, true, &utf16(v), &[]));
    let strings = block(
        "StringFileInfo",
        true,
        &[],
        &[block("040904B0", true, &[], &fields)],
    );
    let vars = block(
        "VarFileInfo",
        true,
        &[],
        &[block("Translation", false, &[9, 4, 0xb0, 4], &[])],
    );
    block("VS_VERSION_INFO", false, &fixed, &[strings, vars])
}

fn main() {
    // MinGW ld can link a system DLL directly, without a separate import library.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let system = PathBuf::from(env::var_os("SystemRoot").expect("Windows host"));
        println!(
            "cargo:rustc-link-arg={}",
            system.join("System32/winsqlite3.dll").display()
        );
    }

    // The standalone Rust GNU distribution has an assembler but no RC compiler.
    // Emit the standard PE resource tree (type -> identifier -> neutral language)
    // in LLVM assembly. The linker supplies the image-relative addresses.
    const ICON: &str = "../src/CodexPulse/Pulse.ico";
    println!("cargo:rerun-if-changed={ICON}");
    let ico = fs::read(ICON).unwrap();
    assert_eq!(&ico[..4], &[0, 0, 1, 0]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert!((1..=256).contains(&count));
    let mut group = ico[..6].to_vec();
    let mut frames = Vec::new();
    for (i, e) in ico[6..6 + count * 16]
        .as_chunks::<16>()
        .0
        .iter()
        .enumerate()
    {
        let len = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
        let off = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
        frames.push(&ico[off..off + len]);
        group.extend_from_slice(&e[..12]);
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }
    // RT_ICON = 3, RT_GROUP_ICON = 14, RT_VERSION = 16.
    let mut asm = String::from(".section .rsrc,\"dr\"\n.Lroot:\n.long 0,0,0,196608\n");
    for t in [3, 14, 16] {
        writeln!(asm, ".long {t}, 0x80000000 + .Ltype{t} - .Lroot").unwrap();
    }
    frames.push(&group);
    let version = version_info();
    frames.push(&version);
    for (t, start, len) in [(3, 0, count), (14, count, 1), (16, count + 1, 1)] {
        writeln!(asm, ".Ltype{t}:\n.long 0,0,0\n.short 0,{len}").unwrap();
        for j in 0..len {
            writeln!(
                asm,
                ".long {}, 0x80000000 + .Llang{} - .Lroot",
                j + 1,
                start + j
            )
            .unwrap();
        }
    }
    for i in 0..frames.len() {
        writeln!(asm, ".Llang{i}:\n.long 0,0,0,65536,0,.Lentry{i} - .Lroot").unwrap();
    }
    for (i, data) in frames.iter().enumerate() {
        writeln!(asm, ".Lentry{i}:\n.rva .Ldata{i}\n.long {},0,0", data.len()).unwrap();
    }
    for (i, data) in frames.iter().enumerate() {
        writeln!(asm, ".balign 4\n.Ldata{i}:").unwrap();
        for chunk in data.chunks(32) {
            write!(asm, ".byte {}", chunk[0]).unwrap();
            for byte in &chunk[1..] {
                write!(asm, ",{byte}").unwrap()
            }
            asm.push('\n');
        }
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("icon.s"),
        asm,
    )
    .unwrap();
}
