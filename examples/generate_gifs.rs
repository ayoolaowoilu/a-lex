use image::{
    Delay, Frame, ImageResult, Rgba, RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};
use std::{fs::File, io::BufWriter, path::Path};

const BG: Rgba<u8> = Rgba([247, 247, 255, 255]);
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
const INK: Rgba<u8> = Rgba([37, 35, 67, 255]);
const MUTED: Rgba<u8> = Rgba([191, 190, 211, 255]);
const PURPLE: Rgba<u8> = Rgba([91, 77, 255, 255]);
const PALE: Rgba<u8> = Rgba([239, 238, 255, 255]);
const GREEN: Rgba<u8> = Rgba([41, 177, 121, 255]);

fn main() -> ImageResult<()> {
    let output = Path::new("site/static/gifs");
    for name in [
        "hero-demo",
        "ownership",
        "onboarding",
        "splash",
        "notifications",
        "build",
    ] {
        let file = File::create(output.join(format!("{name}.gif")))?;
        let mut encoder = GifEncoder::new(BufWriter::new(file));
        encoder.set_repeat(Repeat::Infinite)?;
        let frames = (0..4).map(|phase| {
            Frame::from_parts(
                draw_scene(name, phase),
                0,
                0,
                Delay::from_numer_denom_ms(280, 1),
            )
        });
        encoder.encode_frames(frames)?;
    }
    Ok(())
}

fn draw_scene(name: &str, phase: u32) -> RgbaImage {
    let mut image = RgbaImage::from_pixel(320, 180, BG);
    round_rect(&mut image, 21, 19, 282, 151, 15, Rgba([225, 224, 240, 255]));
    round_rect(&mut image, 18, 15, 282, 151, 15, WHITE);
    round_rect(&mut image, 31, 26, 34, 6, 3, PURPLE);
    circle(&mut image, 276, 29, 3, Rgba([255, 119, 136, 255]));
    circle(&mut image, 287, 29, 3, Rgba([255, 198, 91, 255]));
    circle(&mut image, 298, 29, 3, Rgba([99, 200, 148, 255]));

    match name {
        "hero-demo" => draw_hero(&mut image, phase),
        "ownership" => draw_ownership(&mut image, phase),
        "onboarding" => draw_onboarding(&mut image, phase),
        "splash" => draw_splash(&mut image, phase),
        "notifications" => draw_notifications(&mut image, phase),
        "build" => draw_build(&mut image, phase),
        _ => {}
    }
    image
}

fn draw_hero(image: &mut RgbaImage, phase: u32) {
    round_rect(image, 31, 46, 135, 8, 4, INK);
    round_rect(image, 31, 61, 110, 5, 2, MUTED);
    round_rect(image, 31, 72, 119, 5, 2, MUTED);
    round_rect(image, 31, 89, 73, 21, 6, PURPLE);
    round_rect(image, 31, 119, 119, 28, 7, PALE);
    round_rect(image, 40, 128, 62, 5, 2, PURPLE);
    let y = 43 + phase;
    round_rect(image, 204, y, 65, 109, 13, INK);
    round_rect(image, 209, y + 6, 55, 96, 9, WHITE);
    circle(image, 236, y + 92, 3, PURPLE);
    round_rect(image, 216, y + 20, 40, 24, 5, PALE);
    round_rect(image, 216, y + 53, 34, 5, 2, MUTED);
    round_rect(image, 216, y + 63, 39, 5, 2, MUTED);
}

fn draw_ownership(image: &mut RgbaImage, phase: u32) {
    round_rect(image, 37, 49, 142, 98, 11, PALE);
    round_rect(image, 49, 62, 82, 7, 3, INK);
    round_rect(image, 49, 78, 115, 5, 2, MUTED);
    round_rect(image, 49, 89, 101, 5, 2, MUTED);
    round_rect(image, 49, 108, 108, 25, 6, WHITE);
    round_rect(image, 56, 117, 78, 6, 3, PURPLE);
    let radius = 23 + phase % 2;
    circle(image, 231, 96, radius + 7, PALE);
    circle(
        image,
        231,
        96,
        radius,
        if phase == 3 { GREEN } else { PURPLE },
    );
    line(image, 220, 96, 228, 104, 4, WHITE);
    line(image, 228, 104, 243, 86, 4, WHITE);
}

fn draw_onboarding(image: &mut RgbaImage, phase: u32) {
    round_rect(image, 111, 44, 99, 119, 16, INK);
    round_rect(image, 116, 50, 89, 107, 12, WHITE);
    round_rect(image, 124, 61, 73, 42, 8, PALE);
    circle(image, 160, 82, 15, PURPLE);
    round_rect(image, 128, 112, 65, 6, 3, INK);
    round_rect(image, 132, 124, 57, 4, 2, MUTED);
    for index in 0..3 {
        circle(
            image,
            151 + index * 9,
            145,
            if index == phase % 3 { 4 } else { 2 },
            if index == phase % 3 { PURPLE } else { MUTED },
        );
    }
}

fn draw_splash(image: &mut RgbaImage, phase: u32) {
    round_rect(image, 111, 43, 99, 120, 17, INK);
    round_rect(image, 117, 50, 87, 106, 12, WHITE);
    let radius = 23 + [0, 3, 5, 3][phase as usize];
    circle(image, 160, 95, radius + 9, PALE);
    circle(image, 160, 95, radius, PURPLE);
    circle(image, 160, 95, 10, WHITE);
    round_rect(image, 139, 131, 42, 5, 2, MUTED);
}

fn draw_notifications(image: &mut RgbaImage, phase: u32) {
    round_rect(image, 73, 43, 108, 120, 16, INK);
    round_rect(image, 79, 50, 96, 106, 12, WHITE);
    round_rect(image, 87, 63, 80, 40, 7, PALE);
    round_rect(image, 87, 116, 80, 28, 7, PALE);
    let x = 183u32.saturating_sub(phase * 9);
    round_rect(image, x, 72, 98, 51, 10, WHITE);
    circle(image, x + 17, 91, 9, PURPLE);
    round_rect(image, x + 32, 83, 53, 5, 2, INK);
    round_rect(image, x + 32, 94, 43, 4, 2, MUTED);
    round_rect(image, x + 32, 103, 50, 4, 2, MUTED);
}

fn draw_build(image: &mut RgbaImage, phase: u32) {
    round_rect(image, 34, 49, 151, 91, 10, PALE);
    round_rect(image, 47, 62, 91, 7, 3, INK);
    round_rect(image, 47, 79, 123, 8, 4, Rgba([226, 225, 242, 255]));
    round_rect(
        image,
        47,
        79,
        31 + phase * 27,
        8,
        4,
        if phase == 3 { GREEN } else { PURPLE },
    );
    round_rect(image, 47, 101, 88, 5, 2, MUTED);
    round_rect(image, 47, 112, 64, 5, 2, MUTED);
    round_rect(image, 204, 59, 71, 81, 10, WHITE);
    round_rect(image, 211, 66, 57, 57, 5, PALE);
    for y in 0..7 {
        for x in 0..7 {
            if ((x * 3 + y * 5 + phase) % 4) < 2 {
                rect(image, 216 + x * 7, 71 + y * 7, 4, 4, INK);
            }
        }
    }
    round_rect(image, 216, 129, 47, 5, 2, PURPLE);
}

fn rect(image: &mut RgbaImage, x: u32, y: u32, width: u32, height: u32, color: Rgba<u8>) {
    for py in y..(y + height).min(image.height()) {
        for px in x..(x + width).min(image.width()) {
            image.put_pixel(px, py, color);
        }
    }
}

fn round_rect(
    image: &mut RgbaImage,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    radius: u32,
    color: Rgba<u8>,
) {
    let radius = radius.min(width / 2).min(height / 2) as i32;
    for py in y..(y + height).min(image.height()) {
        for px in x..(x + width).min(image.width()) {
            let px = px as i32;
            let py = py as i32;
            let cx = if px < x as i32 + radius {
                x as i32 + radius
            } else if px >= (x + width) as i32 - radius {
                (x + width) as i32 - radius - 1
            } else {
                px
            };
            let cy = if py < y as i32 + radius {
                y as i32 + radius
            } else if py >= (y + height) as i32 - radius {
                (y + height) as i32 - radius - 1
            } else {
                py
            };
            let dx = px - cx;
            let dy = py - cy;
            if dx * dx + dy * dy <= radius * radius {
                image.put_pixel(px as u32, py as u32, color);
            }
        }
    }
}

fn circle(image: &mut RgbaImage, cx: u32, cy: u32, radius: u32, color: Rgba<u8>) {
    let r = radius as i32;
    for y in (cy as i32 - r).max(0)..=(cy as i32 + r).min(image.height() as i32 - 1) {
        for x in (cx as i32 - r).max(0)..=(cx as i32 + r).min(image.width() as i32 - 1) {
            let dx = x - cx as i32;
            let dy = y - cy as i32;
            if dx * dx + dy * dy <= r * r {
                image.put_pixel(x as u32, y as u32, color);
            }
        }
    }
}

fn line(
    image: &mut RgbaImage,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    thickness: u32,
    color: Rgba<u8>,
) {
    let (mut x0, mut y0) = (x0 as i32, y0 as i32);
    let (x1, y1) = (x1 as i32, y1 as i32);
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    loop {
        let half = (thickness / 2) as i32;
        rect(
            image,
            (x0 - half).max(0) as u32,
            (y0 - half).max(0) as u32,
            thickness,
            thickness,
            color,
        );
        if x0 == x1 && y0 == y1 {
            break;
        }
        let twice_error = 2 * error;
        if twice_error >= dy {
            error += dy;
            x0 += sx;
        }
        if twice_error <= dx {
            error += dx;
            y0 += sy;
        }
    }
}
