// The pictures of the visualizer, see visual.rs. `data`, `last`, `smoothly` and `Spot` come from the renderer.
//
// data[0]  width and height in pixels, width by height, how much of the new picture there is over the last one
// data[1]  how far everything has moved: by itself, by the lows, by the highs; seconds since the last picture
// data[2]  lows, middle, highs, how hard a drum was hit just now
// data[3]  how loud it is, the look (0 glass, 1 flat, 2 soft), how far the newest line is on its way, how many lines
// data[4]  to [6] the colors of the cover, [7] the ground
// data[8]  to [19] the tones, [20] to [31] how high each of them was lately
// data[32] and on: what only one of the pictures needs

const TONES: f32 = 48.0;

fn size() -> vec2f { return data[0].xy; }
fn aspect() -> f32 { return data[0].z; }
fn low() -> f32 { return data[2].x; }
fn mid() -> f32 { return data[2].y; }
fn high() -> f32 { return data[2].z; }
fn hit() -> f32 { return data[2].w; }
fn flat_look() -> bool { return data[3].y > 0.5 && data[3].y < 1.5; }

fn number(at: u32, i: i32) -> f32 {
    let n = u32(clamp(i, 0, 47));
    return data[at + n / 4u][n % 4u];
}
/// One of the rows of tones at `x`, from 0 for the lowest to 1 for the highest, without steps.
fn tone(at: u32, x: f32) -> f32 {
    let f = clamp(x, 0.0, 1.0) * (TONES - 1.0);
    let i = i32(floor(f));
    let t = f - floor(f);
    let u = 1.0 - t;
    // Between four of them, and never higher than the highest.
    return (u * u * u * number(at, i - 1) + (3.0 * t * t * t - 6.0 * t * t + 4.0) * number(at, i)
        + (3.0 * u * u * u - 6.0 * u * u + 4.0) * number(at, i + 1) + t * t * t * number(at, i + 2)) / 6.0;
}

/// The three colors of the cover in a circle.
fn paint(x: f32) -> vec3f {
    let f = fract(x) * 3.0;
    let t = smoothstep(0.0, 1.0, fract(f));
    let i = u32(floor(f)) % 3u;
    return mix(data[4u + i].rgb, data[4u + (i + 1u) % 3u].rgb, t);
}
fn ground() -> vec3f { return data[7].rgb; }

fn hash(p: vec2f) -> f32 {
    var q = fract(p * vec2f(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}
/// What every picture ends with: it comes in over the last one, and is a little rough, so that soft colors have no
/// steps.
fn done(in: Spot, color: vec3f) -> vec4f {
    let before = textureSampleLevel(last, smoothly, in.uv, 0.0).rgb;
    let c = mix(before, clamp(color, vec3f(0.0), vec3f(1.0)), data[0].w);
    return vec4f(c + (hash(in.pos.xy) - 0.5) / 255.0, 1.0);
}
/// From -0.5 to 0.5 from top to bottom, and as much further to the sides as the window is wider.
fn place(uv: vec2f) -> vec2f {
    return (uv - 0.5) * vec2f(aspect(), 1.0);
}

// ----- drops: pieces of glass that swell with their tones and run into each other -----

const DROPS: u32 = 9u;

fn drops(p: vec2f) -> f32 {
    // Exponential, so that all of them melt into each other alike.
    var sum = 0.0;
    for (var i = 0u; i < DROPS; i++) {
        let d = data[32u + i];
        sum += exp(-(length(p - d.xy) - d.z) * 26.0);
    }
    return -log(max(sum, 1e-6)) / 26.0;
}
/// The wall behind the drops.
fn wall(p: vec2f) -> vec3f {
    let t = data[1].x;
    let wide = aspect() * 0.5;
    let a = vec2f(sin(t * 0.31) * wide * 0.8, cos(t * 0.27) * 0.42);
    let b = vec2f(cos(t * 0.23 + 1.0) * wide * 0.9, sin(t * 0.35 + 2.0) * 0.45);
    let c = vec2f(sin(t * 0.19 + 4.0) * wide * 0.7, sin(t * 0.29 + 5.0) * 0.5);
    var color = ground();
    color += data[4].rgb * 0.62 * exp(-dot(p - a, p - a) * 5.0);
    color += data[5].rgb * 0.55 * exp(-dot(p - b, p - b) * 4.0);
    color += data[6].rgb * 0.50 * exp(-dot(p - c, p - c) * 4.6);
    // Waves in it, which the glass bends.
    let wave = sin((p.x * 0.8 + p.y) * 17.0 + sin(p.x * 3.0 + t * 0.6) * 1.6 + t * 0.9);
    return color * (0.94 + 0.10 * wave * (0.5 + 0.5 * mid()));
}
@fragment
fn scene_drops(in: Spot) -> @location(0) vec4f {
    let p = place(in.uv);
    let d = drops(p);
    let e = 0.004;
    let slope = vec2f(drops(p + vec2f(e, 0.0)) - d, drops(p + vec2f(0.0, e)) - d) / e;
    let edge = 1.4 / size().y;
    // Dark below them, where the light does not get.
    let shade = drops(p - vec2f(0.012, 0.035));
    var color = wall(p) * (1.0 - 0.42 * exp(-max(shade, 0.0) * 22.0));
    let inside = clamp(0.5 - d / (2.0 * edge), 0.0, 1.0);
    if inside > 0.0 {
        let deep = clamp(-d / 0.085, 0.0, 1.0);
        let rim = 1.0 - deep;
        let z = sqrt(max(1.0 - rim * rim, 0.0));
        let n = normalize(vec3f(slope * rim, z + 0.08));
        // Which of them is here, for its color.
        var tint = vec3f(0.0);
        var all = 1e-5;
        for (var i = 0u; i < DROPS; i++) {
            let b = data[32u + i];
            let w = exp(-(length(p - b.xy) - b.z) * 12.0);
            tint += paint(b.w) * w;
            all += w;
        }
        tint /= all;
        // Thick glass shows what is on the other side of it.
        let bent = p - n.xy * (0.10 + 0.20 * rim);
        var glass = wall(bent) * 1.12 + tint * (0.20 + 0.22 * z);
        // Light from above on the left, and what comes through at the lower edge.
        let light = normalize(vec3f(-0.45, -0.72, 0.55));
        glass += vec3f(1.0) * pow(max(dot(n, light), 0.0), 34.0) * 0.75;
        glass += tint * pow(max(dot(n.xy, vec2f(0.42, 0.72)), 0.0), 2.2) * 0.60;
        glass += mix(tint, vec3f(1.0), 0.55) * pow(rim, 5.0) * (0.34 + 0.30 * hit());
        color = mix(color, glass, inside);
    }
    return done(in, color);
}

// ----- silk: cloth in the colors of the cover, with light on its folds -----

@fragment
fn scene_silk(in: Spot) -> @location(0) vec4f {
    let t = data[1].x;
    var p = place(in.uv) * 1.55 + vec2f(3.0, 7.0);
    let much = 0.62 + 0.26 * low();
    for (var i = 1; i < 6; i++) {
        let k = f32(i);
        p += vec2f(
            sin(p.y * 1.7 + t * 0.42 + k * 1.3),
            cos(p.x * 1.4 - t * 0.36 + k * 2.1 + data[1].y * 0.22)
        ) * much / k;
    }
    let a = 0.5 + 0.5 * sin(p.x * 1.15 + p.y * 0.7 + t * 0.12);
    let b = 0.5 + 0.5 * sin(p.y * 1.5 - p.x * 0.55 - t * 0.09);
    var color = mix(mix(data[4].rgb, data[5].rgb, smoothstep(0.1, 0.9, a)), data[6].rgb, smoothstep(0.35, 1.0, b) * 0.8);
    // The side of a fold that looks to the light, and the dark one behind it.
    let fold = sin(p.x * 2.3 + p.y * 1.9);
    let next = sin((p.x + 0.16) * 2.3 + (p.y + 0.16) * 1.9);
    color *= 0.50 + 0.26 * fold + 0.20 * low();
    color += mix(color, vec3f(1.0), 0.35) * smoothstep(0.55, 1.0, fold) * (0.10 + 0.46 * mid());
    color += vec3f(1.0) * pow(max(fold, 0.0), 18.0) * max(fold - next, 0.0) * (0.12 + 0.9 * high());
    let q = in.uv - 0.5;
    color = mix(color, ground(), smoothstep(0.28, 0.95, length(q)) * 0.62);
    return done(in, color);
}

// ----- bars: the tones side by side -----

@fragment
fn scene_bars(in: Spot) -> @location(0) vec4f {
    let px = in.uv * size();
    let hard = flat_look();
    // Whole pixels, or some bars would be wider than others.
    let count = TONES;
    let each = max(floor(size().x * 0.94 / count), 3.0);
    let gap = max(floor(each * select(0.34, 0.18, hard)), 1.0);
    let left = floor((size().x - each * count + gap) * 0.5);
    let i = floor((px.x - left) / each);
    let x = px.x - left - i * each;
    let wide = each - gap;
    // The floor stays above the controls, also in a small window.
    let floor_y = floor(size().y * data[7].w);
    let most = floor_y - size().y * 0.18;
    var color = ground() * (1.0 + 0.5 * in.uv.y);
    if hard {
        color = ground();
    }
    if i >= 0.0 && i < count {
        let n = i32(i);
        let least = wide * select(1.0, 0.3, hard);
        let tall = max(floor(number(8u, n) * most), least);
        let top = max(floor(number(20u, n) * most), least);
        let c = paint(i / count * 0.66);
        let y = floor_y - px.y;
        if hard {
            let there = select(0.0, 1.0, x >= 0.0 && x < wide);
            // What was reached lately stands behind in a darker tone, and its end is a line.
            if y >= 0.0 && y < top { color = mix(color, c * 0.34, there); }
            if y >= 0.0 && y < tall { color = mix(color, c, there); }
            let cap = max(floor(size().y * 0.006), 2.0);
            if y >= top + cap && y < top + cap * 2.0 { color = mix(color, mix(c, vec3f(1.0), 0.6), there); }
        } else {
            let r = min(wide * 0.5, tall * 0.5);
            let bar = capsule(vec2f(x - wide * 0.5, y - tall * 0.5), vec2f(wide * 0.5, tall * 0.5), r);
            let up = clamp(y / max(tall, 1.0), 0.0, 1.0);
            color += c * 0.30 * exp(-max(bar, 0.0) / (each * 0.8)) * number(8u, n);
            color = mix(color, mix(c * 0.62, mix(c, vec3f(1.0), 0.22), up), clamp(0.5 - bar, 0.0, 1.0));
            let dot_ = length(vec2f(x - wide * 0.5, y - top - wide * 1.1)) - wide * 0.32;
            color = mix(color, mix(c, vec3f(1.0), 0.5), clamp(0.5 - dot_, 0.0, 1.0) * smoothstep(0.02, 0.10, number(20u, n)));
            // Standing in the floor below them.
            if y < 0.0 {
                let down = -y;
                let there = capsule(vec2f(x - wide * 0.5, down - tall * 0.5), vec2f(wide * 0.5, tall * 0.5), r);
                color = mix(color, c * 0.5, clamp(0.5 - there, 0.0, 1.0) * 0.42 * exp(-down / (size().y * 0.055)));
            }
        }
    }
    return done(in, color);
}
fn capsule(p: vec2f, reach: vec2f, r: f32) -> f32 {
    let q = abs(p) - reach + r;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// ----- ridges: what was heard in the last seconds, line behind line -----

@fragment
fn scene_ridges(in: Spot) -> @location(0) vec4f {
    let rows = u32(data[3].w);
    let on_way = data[3].z;
    var color = ground() * (0.55 + 0.5 * in.uv.y);
    let thick = 1.15 * size().y / 720.0 + 0.35;
    for (var r = 0u; r < rows; r++) {
        let deep = f32(r) + on_way;
        let k = 1.0 / (1.0 + deep * 0.075);
        // The first one stands in front, the last ones far away.
        let base = 0.16 + 0.78 * k;
        let tall = 0.34 * k;
        if in.uv.y > base + 0.01 || in.uv.y < base - tall * 1.05 - 0.01 { continue; }
        let x = (in.uv.x - 0.5) / (k * 1.12 + 0.02) + 0.5;
        if x < 0.0 || x > 1.0 { continue; }
        // The lows in the middle and the highs on both sides, as high as hills are there.
        let m = abs(x - 0.5) * 2.0;
        let e = 0.004;
        let hill = (1.0 - m * m * m) * tall;
        let at = 32u + r * 12u;
        let y = base - tone(at, m * 0.94) * hill;
        let beside = base - tone(at, (m + e) * 0.94) * hill;
        let slope = (beside - y) / (e * 0.5 * (k * 1.12 + 0.02) * aspect());
        let far = (in.uv.y - y) * size().y / sqrt(1.0 + slope * slope);
        let seen = pow(k, 1.1) * smoothstep(f32(rows), f32(rows) * 0.6, deep) * smoothstep(0.0, 0.5, deep + 0.15);
        let c = paint(0.02 + deep / f32(rows) * 0.62);
        let line = clamp(thick * k + 0.5 - abs(far), 0.0, 1.0);
        if far > 0.0 {
            // In front of everything that is further away.
            let under = mix(ground() * 0.5, c, 0.20 * exp(-far / (size().y * 0.05 * k)) * seen);
            color = mix(under, mix(c, vec3f(1.0), 0.25), line * seen);
            break;
        }
        color = mix(color, mix(c, vec3f(1.0), 0.25), line * seen);
        if line > 0.5 { break; }
    }
    return done(in, color);
}

// ----- ink: a ring of all tones that leaves its color behind -----

@fragment
fn scene_ink(in: Spot) -> @location(0) vec4f {
    let p = place(in.uv);
    let dt = data[1].w;
    let t = data[1].x;
    let r = length(p);
    let angle = atan2(p.x, -p.y);
    // What was there goes outward and turns.
    let away = exp(-dt * (0.34 + 0.9 * low()));
    let turn = dt * (0.16 * sin(t * 0.21) + 0.22 * sin(r * 5.0 - t * 0.4));
    let bend = vec2f(sin(p.y * 7.0 + t * 0.7), cos(p.x * 6.0 - t * 0.6)) * dt * 0.030;
    let origin = vec2f(p.x * cos(turn) - p.y * sin(turn), p.x * sin(turn) + p.y * cos(turn)) * away + bend;
    var before = textureSampleLevel(last, smoothly, origin / vec2f(aspect(), 1.0) + 0.5, 0.0).rgb;
    before = max(before * exp(-dt * 0.85) - ground() * dt * 0.4 - vec3f(dt * 0.055), vec3f(0.0));
    var color = max(before, ground() * 0.55);
    // The lows at the top and the highs at the bottom, on both sides alike.
    let x = abs(angle) / 3.14159265;
    let ring = 0.150 + 0.035 * low() + 0.17 * tone(8u, x);
    let e = 0.012;
    let slope = (tone(8u, x + e) - tone(8u, x)) * 0.17 / (e * 3.14159 * max(r, 0.05));
    let far = abs(r - ring) / sqrt(1.0 + slope * slope);
    let c = paint(x * 0.5 + t * 0.045);
    color += c * (0.92 * smoothstep(0.0055, 0.0015, far) + 0.16 * exp(-far * 70.0)) * (0.55 + 0.45 * data[3].x + 0.3 * hit());
    if r < ring {
        color = mix(color, ground() * 0.5, 0.7 * smoothstep(0.0, 0.02, ring - r));
    }
    return done(in, color);
}
