// The whole terminal is one triangle. Each pixel works out which cell it is in,
// reads that cell's 16 bytes and at most one texel. No vertex data, no blending.

struct Params {
    grid: vec2<i32>,        // columns, rows
    cell: vec2<i32>,        // cell size in pixels
    pad: vec2<i32>,         // offset of the grid in the window
    cursor: vec2<i32>,      // cursor cell
    cursor_shape: u32,      // 0 none, 1 block, 2 beam, 3 underline, 4 hollow
    cursor_width: i32,      // in cells
    cursor_color: u32,
    background: u32,
    line_y: i32,            // underline top
    line_h: i32,            // line thickness
    strike_y: i32,
    inv_cell: vec2<f32>,    // 1 / cell: integer division is slow on GPUs
}

var<immediate> p: Params;
@group(0) @binding(0) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(1) var mask_atlas: texture_2d<f32>;
@group(0) @binding(2) var color_atlas: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}

fn rgb(c: u32) -> vec3<f32> {
    return vec3<f32>(f32((c >> 16u) & 255u), f32((c >> 8u) & 255u), f32(c & 255u)) / 255.0;
}

// A slot is its column and row in the atlas, one byte each.
fn slot_origin(slot: u32) -> vec2<i32> {
    return vec2<i32>(vec2<u32>(slot & 255u, slot >> 8u)) * p.cell;
}

fn underline(style: u32, q: vec2<i32>, x: i32) -> f32 {
    let y = q.y - p.line_y;
    let h = p.line_h;
    switch style {
        case 1u: { return f32(y >= 0 && y < h); }
        case 2u: { return f32((y >= -h && y < 0) || (y >= h && y < 2 * h)); }
        case 3u: {
            let t = f32(h);
            let wave = sin((f32(q.x) + 0.5) / f32(p.cell.x) * 6.2831853) * t;
            return clamp(t * 0.5 + 0.5 - abs(f32(y) + 0.5 - t * 0.5 - wave), 0.0, 1.0);
        }
        case 4u: { return f32(y >= 0 && y < h && (x / h) % 2 == 0); }
        case 5u: { return f32(y >= 0 && y < h && (q.x * 4 / p.cell.x) % 4 < 2); }
        default: { return 0.0; }
    }
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(pos.xy) - p.pad;
    if px.x < 0 || px.y < 0 || px.x >= p.grid.x * p.cell.x || px.y >= p.grid.y * p.cell.y {
        return vec4<f32>(rgb(p.background), 1.0);
    }
    // Pixel centres are at least half a pixel from any cell edge, so this is exact.
    let c = vec2<i32>((vec2<f32>(px) + 0.5) * p.inv_cell);
    let q = px - c * p.cell;
    let d = cells[c.y * p.grid.x + c.x];
    var fg = rgb(d.y);
    var bg = rgb(d.z);
    var line = rgb(d.w);

    // Cursor. A block swaps colours; the other shapes paint over the cell.
    var over = false;
    if p.cursor_shape != 0u && c.y == p.cursor.y && c.x >= p.cursor.x && c.x < p.cursor.x + p.cursor_width {
        let t = max(p.line_h, p.cell.x / 8);
        let x = px.x - p.cursor.x * p.cell.x;
        let w = p.cursor_width * p.cell.x;
        switch p.cursor_shape {
            case 1u: { fg = bg; line = bg; bg = rgb(p.cursor_color); }
            case 2u: { over = x < t; }
            case 3u: { over = q.y >= p.cell.y - t; }
            default: { over = x < p.line_h || x >= w - p.line_h || q.y < p.line_h || q.y >= p.cell.y - p.line_h; }
        }
    }
    if over { return vec4<f32>(rgb(p.cursor_color), 1.0); }

    var out = bg;
    let slot = d.x & 0xffffu;
    if slot != 0u {
        if (d.x & 0x10000u) != 0u {
            let t = textureLoad(color_atlas, slot_origin(slot) + q, 0);
            out = t.rgb + bg * (1.0 - t.a); // premultiplied
        } else {
            out = mix(bg, fg, textureLoad(mask_atlas, slot_origin(slot) + q, 0).r);
        }
    }
    let ul = (d.x >> 17u) & 7u;
    if ul != 0u { out = mix(out, line, underline(ul, q, px.x)); }
    if (d.x & 0x100000u) != 0u && q.y >= p.strike_y && q.y < p.strike_y + p.line_h { out = fg; }
    return vec4<f32>(out, 1.0);
}
