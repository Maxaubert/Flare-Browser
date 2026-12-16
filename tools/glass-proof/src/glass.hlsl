// Liquid glass over a live texture. One quad per shape; the output is premultiplied, so everything outside the
// shape and its shadow stays transparent and the real page shows through the compositor untouched.

cbuffer Shape : register(b0) {
    float4 rect;     // x, y, width, height in px
    float4 lens;     // corner radius, bezel width, thickness, refraction index
    float4 look;     // dispersion, frost (0 sharp .. 1 blurred), saturation, tint alpha
    float4 tint;     // tint rgb, base depth of the slab
    float4 screen;   // width, height, kind (0 glass, 1 flat fill, 2 copy probe), shadow alpha
};

Texture2D sharpTex : register(t0);
Texture2D blurTex : register(t1);
SamplerState samp : register(s0);

struct V { float4 pos : SV_Position; };

V vs(uint id : SV_VertexID) {
    float pad = screen.z < 0.5 ? 48.0 : 0.0;
    float2 c = float2(id & 1, id >> 1);
    float2 p = rect.xy - pad + c * (rect.zw + 2 * pad);
    V o;
    o.pos = float4(p.x / screen.x * 2 - 1, 1 - p.y / screen.y * 2, 0, 1);
    return o;
}

// Signed distance to a rounded rectangle, and the outward normal.
float sdRound(float2 p, float2 half_, float r, out float2 n) {
    float2 s = float2(p.x < 0 ? -1.0 : 1.0, p.y < 0 ? -1.0 : 1.0);
    float2 q = abs(p) - (half_ - r);
    if (q.x > 0 && q.y > 0) n = normalize(q) * s;
    else if (q.x > q.y) n = float2(s.x, 0);
    else n = float2(0, s.y);
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}

float3 sampleGlass(float2 px, float frost) {
    float2 uv = px / screen.xy;
    float3 a = sharpTex.SampleLevel(samp, uv, 0).rgb;
    float3 b = blurTex.SampleLevel(samp, uv, 0).rgb;
    return lerp(a, b, frost);
}

float4 ps(V i) : SV_Target {
    float2 p = i.pos.xy;
    float2 half_ = rect.zw * 0.5;
    float2 centre = rect.xy + half_;
    float r = min(lens.x, min(half_.x, half_.y));
    float2 n;
    float d = sdRound(p - centre, half_, r, n);
    float cover = saturate(0.5 - d);

    if (screen.z > 1.5) // probe: the captured picture, straight
        return float4(sharpTex.SampleLevel(samp, p / screen.xy, 0).rgb, 1) * cover;
    if (screen.z > 0.5) // flat fill (stands for the app's own UI on the glass)
        return float4(tint.rgb, 1) * (cover * look.w);

    // Lens: a convex bezel along the rim (squircle profile), flat in the middle.
    float depth = max(-d, 0);
    float t = saturate(depth / lens.y);
    float u = 1 - t;
    float inner = max(1 - u * u * u * u, 1e-4);
    float height = pow(inner, 0.25);
    float slope = pow(inner, -0.75) * u * u * u * lens.z / lens.y;
    float incident = atan(slope);
    float refracted = asin(sin(incident) / lens.w);
    float bend = tan(incident - refracted) * (height * lens.z + tint.a);
    if (t >= 1) bend = 0;

    // Rays land toward the middle of the slab; red, green and blue bend by different amounts.
    // The frost is thinner at the rim, so the bend stays readable on frosted panels too.
    float frost = look.y * (0.2 + 0.8 * smoothstep(0.15, 1.0, t));
    float3 col;
    col.r = sampleGlass(p - n * bend * (1 - look.x), frost).r;
    col.g = sampleGlass(p - n * bend, frost).g;
    col.b = sampleGlass(p - n * bend * (1 + look.x), frost).b;

    float luma = dot(col, float3(0.2126, 0.7152, 0.0722));
    col = saturate(lerp(luma.xxx, col, look.z));
    col = lerp(col, tint.rgb, look.w);

    // Light from the top left: a hairline rim on the edges facing it and its opposite, a soft inner glow.
    float2 light = normalize(float2(-0.55, -0.83));
    float facing = abs(dot(n, light));
    float rim = smoothstep(2.4, 0.4, depth) * (0.28 + 0.72 * pow(facing, 3));
    float glow = pow(saturate(1 - depth / (lens.y * 0.8)), 2) * 0.16 * pow(facing, 2);
    float shade = pow(saturate(1 - depth / lens.y), 2) * 0.14 * saturate(dot(n, -light));
    col = col * (1 - shade) + glow;
    col = lerp(col, float3(1, 1, 1), rim);

    // Soft drop shadow outside the slab.
    float2 n2;
    float ds = sdRound(p - centre - float2(0, 10), half_, r, n2);
    float shadow = screen.w * (1 - smoothstep(-20.0, 34.0, ds));

    return float4(saturate(col) * cover, cover + shadow * (1 - cover));
}

// --- the frost: half size, then a two-pass Gaussian ---

struct B { float4 pos : SV_Position; float2 uv : TEXCOORD; };

B vsFull(uint id : SV_VertexID) {
    float2 c = float2((id << 1) & 2, id & 2);
    B o;
    o.pos = float4(c * float2(2, -2) + float2(-1, 1), 0, 1);
    o.uv = c;
    return o;
}

// rect.xy = one step in uv along the blur's direction.
float4 psBlur(B i) : SV_Target {
    static const float w[9] = { 0.1028, 0.0997, 0.0909, 0.0779, 0.0628, 0.0476, 0.0339, 0.0227, 0.0143 };
    float3 sum = sharpTex.SampleLevel(samp, i.uv, 0).rgb * w[0];
    float total = w[0];
    [unroll] for (int k = 1; k < 9; k++) {
        sum += sharpTex.SampleLevel(samp, i.uv + rect.xy * k, 0).rgb * w[k];
        sum += sharpTex.SampleLevel(samp, i.uv - rect.xy * k, 0).rgb * w[k];
        total += 2 * w[k];
    }
    return float4(sum / total, 1);
}

// --- the app's own chrome: premultiplied pixels, one to one, never filtered ---

Texture2D chromeTex : register(t2);

float4 psChrome(B i) : SV_Target {
    return chromeTex.Load(int3(i.pos.xy, 0));
}
