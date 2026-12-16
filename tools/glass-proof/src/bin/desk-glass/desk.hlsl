// Clear liquid glass over a picture of what is behind the window. The picture has the window's size and lies 1:1
// under it. Output is premultiplied: outside the slab only the drop shadow, so the real desktop shows there.

cbuffer C : register(b0) {
    float4 rect;   // this shape: x, y, w, h (px)
    float4 lens;   // radius, bezel width, bend (px at the rim), dispersion
    float4 look;   // frost level (0..3), tint strength, kind (0 slab, 1 raised piece), shadow alpha
    float4 hole;   // the page: x, y, w, h (px)
    float4 more;   // window width, height, scale, hole radius
};

Texture2D sharpTex : register(t0);
Texture2D blur1 : register(t1);
Texture2D blur2 : register(t2);
Texture2D blur3 : register(t3);
Texture2D chromeTex : register(t4);
SamplerState samp : register(s0);

struct V { float4 pos : SV_Position; float2 uv : TEXCOORD; };

V vsFull(uint id : SV_VertexID) {
    float2 c = float2((id << 1) & 2, id & 2);
    V o;
    o.pos = float4(c * float2(2, -2) + float2(-1, 1), 0, 1);
    o.uv = c;
    return o;
}

float sdRound(float2 p, float2 h, float r, out float2 n) {
    float2 s = float2(p.x < 0 ? -1.0 : 1.0, p.y < 0 ? -1.0 : 1.0);
    float2 q = abs(p) - (h - r);
    if (q.x > 0 && q.y > 0) n = normalize(q) * s;
    else if (q.x > q.y) n = float2(s.x, 0);
    else n = float2(0, s.y);
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

// Frost 0..3 walks from the sharp picture to the widest blur.
float3 behind(float2 px, float frost) {
    float2 uv = px / more.xy;
    float3 c = sharpTex.SampleLevel(samp, uv, 0).rgb;
    c = lerp(c, blur1.SampleLevel(samp, uv, 0).rgb, saturate(frost));
    if (frost > 1) c = lerp(c, blur2.SampleLevel(samp, uv, 0).rgb, saturate(frost - 1));
    if (frost > 2) c = lerp(c, blur3.SampleLevel(samp, uv, 0).rgb, saturate(frost - 2));
    return c;
}

// How light the surroundings are (0 dark, 1 light), very smooth so ink does not change within a letter.
float lightness(float2 px) {
    return smoothstep(0.60, 0.70, luma(blur3.SampleLevel(samp, px / more.xy, 0).rgb));
}

float4 psGlass(V i) : SV_Target {
    float2 p = i.pos.xy;
    float s = more.z;
    float2 h = rect.zw * 0.5;
    float2 centre = rect.xy + h;
    float r = min(lens.x, min(h.x, h.y));
    float2 n;
    float d = sdRound(p - centre, h, r, n);
    float cover = saturate(0.5 - d);
    bool slab = look.z < 0.5;

    float depth = max(-d, 0);
    float t = saturate(depth / lens.y);
    // The bevel: nothing in the flat middle, steeply more toward the rim (rays turn inward).
    float bend = lens.z * pow(1 - t, 2.4);
    // The rim is always clearer than the middle, so the bend can be seen.
    float frost = look.x * (0.15 + 0.85 * smoothstep(0.25, 1.0, t));
    float3 col;
    col.r = behind(p - n * bend * (1 - lens.w), frost).r;
    col.g = behind(p - n * bend, frost).g;
    col.b = behind(p - n * bend * (1 + lens.w), frost).b;

    float l = luma(col);
    col = saturate(lerp(l.xxx, col, 1.22));
    // Adaptive tint: a little toward white over light surroundings, toward black over dark ones.
    float light = lightness(p - n * bend);
    float3 tint = lerp(float3(0.04, 0.05, 0.08), float3(0.97, 0.98, 1.0), light);
    col = lerp(col, tint, look.y);
    if (!slab) col = lerp(col, float3(1, 1, 1), lerp(0.09, 0.30, light));

    // Thin specular line where the edge faces the light (top left) or away from it, a soft glow inside it.
    float2 lightDir = normalize(float2(-0.6, -0.8));
    float facing = dot(n, lightDir);
    float spec = pow(saturate(facing), 3) + 0.65 * pow(saturate(-facing), 5);
    float hair = smoothstep(1.7 * s, 0.2 * s, depth);
    float glow = pow(saturate(1 - depth / (lens.y * 0.55)), 3);
    col += glow * spec * 0.16;
    col = lerp(col, float3(1, 1, 1), saturate(hair * (0.07 + 0.90 * spec)));
    // The far side of the bevel is a touch darker: thickness.
    col *= 1 - 0.10 * pow(saturate(1 - depth / lens.y), 2) * saturate(-facing) * (1 - hair);

    float2 n2;
    if (slab) {
        // The page is a hole: the web view lies under our picture.
        float2 hh = hole.zw * 0.5;
        float dh = sdRound(p - hole.xy - hh, hh, more.w, n2);
        float inHole = saturate(0.5 - dh);
        // A soft shade and a hair of light around the page card.
        col *= 1 - 0.16 * exp(-max(dh, 0) / (5 * s));
        col = lerp(col, float3(1, 1, 1), smoothstep(1.4 * s, 0.0, abs(dh - 0.7 * s)) * 0.30);
        float alpha = cover * (1 - inHole);
        float ds = sdRound(p - centre - float2(0, 9 * s), h, r, n2);
        float shadow = look.w * (1 - smoothstep(-14.0 * s, 26.0 * s, ds)) * (1 - cover);
        return float4(saturate(col) * alpha, alpha + shadow);
    }
    // A raised piece: its own small shadow onto the slab.
    float ds = sdRound(p - centre - float2(0, 3 * s), h, r, n2);
    float shadow = look.w * (1 - smoothstep(-4.0 * s, 9.0 * s, ds)) * (1 - cover);
    return float4(saturate(col) * cover, cover + shadow);
}

// The app's own chrome (premultiplied), 1:1. White and grey ink turns dark over light surroundings, and gets a
// faint halo of the other colour so it stays readable over busy content.
float4 psChrome(V i) : SV_Target {
    int3 at = int3(i.pos.xy, 0);
    float4 c = chromeTex.Load(at);
    float light = lightness(i.pos.xy);
    int o = max(1, (int)round(more.z));
    float halo = 0;
    [unroll] for (int y = -1; y <= 1; y++)
        [unroll] for (int x = -1; x <= 1; x++)
            halo += chromeTex.Load(at + int3(x * o, y * o, 0)).a;
    halo = saturate(halo / 6.0) * (1 - c.a) * 0.30;
    if (c.a > 0.001) {
        float3 ink = c.rgb / c.a;
        float sat = max(ink.r, max(ink.g, ink.b)) - min(ink.r, min(ink.g, ink.b));
        // Favicons keep their colours.
        if (sat < 0.20) ink = lerp(ink, float3(0.06, 0.07, 0.10), light);
        c.rgb = ink * c.a;
    }
    float3 haloCol = lerp(float3(0, 0, 0), float3(1, 1, 1), light);
    return float4(c.rgb + haloCol * halo, c.a + halo);
}

// rect.xy = one step in uv along the blur's direction; zero is a plain bilinear shrink.
float4 psBlur(V i) : SV_Target {
    static const float w[5] = { 0.2270, 0.1945, 0.1216, 0.0541, 0.0162 };
    float3 sum = sharpTex.SampleLevel(samp, i.uv, 0).rgb * w[0];
    [unroll] for (int k = 1; k < 5; k++) {
        sum += sharpTex.SampleLevel(samp, i.uv + rect.xy * k, 0).rgb * w[k];
        sum += sharpTex.SampleLevel(samp, i.uv - rect.xy * k, 0).rgb * w[k];
    }
    return float4(sum / (w[0] + 2 * (w[1] + w[2] + w[3] + w[4])), 1);
}

// Draws nothing where the two pictures are equal: an occlusion query then counts the changed pixels.
float4 psDiff(V i) : SV_Target {
    int3 at = int3(i.pos.xy, 0);
    float3 d = abs(sharpTex.Load(at).rgb - blur1.Load(at).rgb);
    if (max(d.r, max(d.g, d.b)) < 0.002) discard;
    return 0;
}
