//! Inspect the actual UAC target as data. Never run it or load its imports.
#![cfg(all(windows, target_env = "msvc"))]

#[test]
fn phone_folder_loader() {
    let image = std::fs::read(env!("CARGO_BIN_EXE_notchera")).unwrap();
    let word = |p: usize| u16::from_le_bytes(image[p..p + 2].try_into().unwrap()) as usize;
    let dword = |p: usize| u32::from_le_bytes(image[p..p + 4].try_into().unwrap()) as usize;
    let pe = dword(0x3c);
    assert_eq!(&image[pe..pe + 4], b"PE\0\0");
    let optional = pe + 24;
    // DataDirectory in IMAGE_OPTIONAL_HEADER and DependentLoadFlags in
    // IMAGE_LOAD_CONFIG_DIRECTORY have different offsets on PE32 and PE32+.
    let (directories, flags) = match word(optional) {
        0x10b => (optional + 96, 54),
        0x20b => (optional + 112, 78),
        _ => panic!("unknown PE format"),
    };
    let directory = |index: usize| directories + 8 * index;
    let sections = optional + word(pe + 20);
    let offset = |rva: usize| {
        for i in 0..word(pe + 6) {
            let s = sections + i * 40;
            let delta = rva.wrapping_sub(dword(s + 12));
            if delta < dword(s + 16) {
                return dword(s + 20) + delta;
            }
        }
        panic!("unmapped RVA {rva:#x}");
    };

    let load = directory(10);
    assert!(dword(load + 4) >= flags + 2, "missing PE load config");
    let config = offset(dword(load));
    assert!(dword(config) >= flags + 2, "truncated PE load config");
    assert_eq!(word(config + flags), 0x800, "expected LOAD_LIBRARY_SEARCH_SYSTEM32");
    assert_eq!(
        &image[directory(13)..directory(13) + 8],
        &[0; 8],
        "review new delay imports before enabling UAC"
    );

    // Only OS DLLs, API sets and the system-installed MSVC runtime. Review
    // additions here alongside installer/notchera.iss before shipping.
    let system = "advapi32 bcrypt bcryptprimitives crypt32 d2d1 d3d11 dwrite dwmapi dxgi gdi32 iphlpapi kernel32
                  netapi32 ntdll ole32 oleaut32 pdh powrprof propsys psapi setupapi shell32 shlwapi user32
                  vcruntime140 version winmm wlanapi ws2_32 wtsapi32";
    let mut import = offset(dword(directory(1)));
    let mut count = 0;
    while dword(import + 12) != 0 {
        let name = &image[offset(dword(import + 12))..];
        let dll = std::ffi::CStr::from_bytes_until_nul(name).unwrap().to_str().unwrap().to_ascii_lowercase();
        let stem = dll.strip_suffix(".dll").unwrap();
        let api_set = stem.starts_with("api-ms-win-") && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        assert!(api_set || system.split_whitespace().any(|s| s == stem), "review new static import {dll}");
        count += 1;
        import += 20;
    }
    assert!(count > 0);

    // Require the embedded process manifest (RT_MANIFEST / 1 / language).
    // A single reviewed manifest, with no private assembly or file mappings.
    let resources = offset(dword(directory(2)));
    let entries = |dir: usize| {
        let start = dir + 16;
        (start..start + (word(dir + 12) + word(dir + 14)) * 8).step_by(8)
    };
    let mut dir = resources;
    for id in [24, 1] {
        let entry = entries(dir).find(|&e| dword(e) == id).expect("missing embedded application manifest");
        dir = resources + (dword(entry + 4) & 0x7fff_ffff);
    }
    assert_eq!(entries(dir).len(), 1);
    let data = resources + dword(dir + 16 + 4);
    let start = offset(dword(data));
    let manifest = std::str::from_utf8(&image[start..start + dword(data + 4)]).unwrap();
    assert_eq!(manifest, include_str!("../res/poni.manifest"));
    for tag in manifest.split('<').skip(1) {
        let element = tag.split(|c: char| c.is_whitespace() || c == '>' || c == '/').next().unwrap();
        let name = element.rsplit(':').next().unwrap();
        assert!(
            !matches!(name, "dependency" | "dependentAssembly" | "file" | "probing" | "bindingRedirect"),
            "review manifest {name}"
        );
    }
    println!("DependentLoadFlags = 0x800, {count} static imports, no delay imports, embedded RT_MANIFEST #1");
}
