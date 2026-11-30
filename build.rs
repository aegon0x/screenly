//! Renders assets/logo.svg into the window/sidebar PNG and a multi-size .ico,
//! and embeds the .ico as the Windows executable icon.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/logo.svg");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let svg = std::fs::read_to_string("assets/logo.svg").expect("assets/logo.svg");
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).expect("valid SVG");

    let render = |size: u32| -> Vec<u8> {
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
        let scale = size as f32 / tree.size().width();
        resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
        let rgba: Vec<u8> = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            &rgba,
            size,
            size,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
        png
    };

    std::fs::write(out.join("logo.png"), render(256)).unwrap();

    // .ico with PNG-compressed entries (supported since Windows Vista).
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256];
    let pngs: Vec<Vec<u8>> = sizes.iter().map(|s| render(*s)).collect();
    let mut ico = vec![0, 0, 1, 0];
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, png) in sizes.iter().zip(&pngs) {
        let d = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend_from_slice(&[d, d, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for png in &pngs {
        ico.extend_from_slice(png);
    }
    let ico_path = out.join("icon.ico");
    std::fs::write(&ico_path, ico).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico_path.to_str().unwrap());
        res.set("FileDescription", "Screenly - video screenshots and image hosting");
        res.set("ProductName", "Screenly");
        res.compile().expect("embed icon (the GNU toolchain needs windres on PATH - use build.ps1)");
    }
}
