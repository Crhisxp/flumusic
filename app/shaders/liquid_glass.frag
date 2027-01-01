#include <flutter/runtime_effect.glsl>

// Auto-bound by Flutter ImageFilter.shader (slots 0..1).
uniform vec2 uSize;
// Custom Liquid Glass v2 optical lens uniforms (slots 2..21).
uniform vec2 uWidgetSizePx;
uniform float uRadiusPx;
uniform float uDpr;
uniform float uBevelWidthDp;
uniform float uRefractDp;
uniform float uChromaDp;
uniform float uSaturation;
uniform float uVibrance;
uniform float uRimIntensity;
uniform float uInnerCaustic;
uniform vec3 uTintRgb;
uniform float uTintAlpha;
uniform float uIsLightTheme;
uniform vec2 uOriginPx;
uniform float uMagnification;
uniform float uMirrorReflectivity;
// Auto-bound backdrop texture (sampler 0).
uniform sampler2D uTexture;

out vec4 fragColor;

float roundedBoxSdf(vec2 p, vec2 halfSize, float radius) {
  vec2 q = abs(p) - halfSize + vec2(radius);
  return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

vec2 roundedBoxNormal(vec2 p, vec2 halfSize, float radius) {
  vec2 s = vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0);
  vec2 q = abs(p) - halfSize + vec2(radius);
  vec2 grad;
  if (q.x > 0.0 && q.y > 0.0) {
    float lenQ = length(q);
    grad = lenQ > 0.0001 ? (q / lenQ) : vec2(0.0, 1.0);
  } else if (q.x > q.y) {
    grad = vec2(1.0, 0.0);
  } else {
    grad = vec2(0.0, 1.0);
  }
  return grad * s;
}

vec3 applyVibrancy(vec3 rgb, float saturation, float vibrance) {
  float luma = dot(rgb, vec3(0.2126, 0.7152, 0.0722));
  float maxC = max(rgb.r, max(rgb.g, rgb.b));
  float minC = min(rgb.r, min(rgb.g, rgb.b));
  float satCurrent = maxC - minC;
  float satGain = saturation + vibrance * (1.0 - satCurrent);
  return clamp(mix(vec3(luma), rgb, satGain), 0.0, 1.0);
}

void main() {
  vec2 fragCoord = FlutterFragCoord().xy;
  vec2 safeSize = max(uSize, vec2(1.0));

  float dpr = max(uDpr, 1.0);
  bool hasWidgetSize = uWidgetSizePx.x > 0.5 && uWidgetSizePx.y > 0.5;
  bool hasOrigin = uOriginPx.x >= -0.5 && uOriginPx.y >= -0.5;
  vec2 widgetSize = hasWidgetSize ? min(safeSize, uWidgetSizePx) : safeSize;
  vec2 halfSize = widgetSize * 0.5;

  // Coordinate-space reconciliation across Impeller backends:
  // 1) Full-screen/large snapshot with screen-space fragCoord near uOriginPx ->
  //    center at uOriginPx + halfSize and sample directly at fragCoord / safeSize.
  // 2) Tight (possibly blur-padded) snapshot with screen-space fragCoord ->
  //    subtract uOriginPx for local coords and compensate symmetric blur padding
  //    so the backdrop never shifts vertically or cuts horizontally when Y moves.
  // 3) Tight snapshot in local filter space (0..uSize) -> center at safeSize * 0.5.
  vec2 centered;
  vec2 uv;
  vec2 uvExtent = safeSize;
  float originMargin = 24.0 * dpr;
  bool fragNearOrigin = hasOrigin &&
      fragCoord.x >= uOriginPx.x - originMargin &&
      fragCoord.x <= uOriginPx.x + widgetSize.x + originMargin &&
      fragCoord.y >= uOriginPx.y - originMargin &&
      fragCoord.y <= uOriginPx.y + widgetSize.y + originMargin;
  bool largeSnapshot = hasWidgetSize &&
      hasOrigin &&
      (safeSize.x > widgetSize.x * 1.35 || safeSize.y > widgetSize.y * 1.35);
  bool screenSpaceCoord = hasOrigin &&
      (fragCoord.x > safeSize.x + 2.0 || fragCoord.y > safeSize.y + 2.0);

  if (largeSnapshot && fragNearOrigin) {
    centered = fragCoord - (uOriginPx + halfSize);
    uv = clamp(fragCoord / safeSize, vec2(0.0), vec2(1.0));
  } else if (screenSpaceCoord) {
    vec2 localCoord = fragCoord - uOriginPx;
    centered = localCoord - halfSize;
    vec2 symmetricPad = max(safeSize - widgetSize, vec2(0.0)) * 0.5;
    uv = clamp((localCoord + symmetricPad) / safeSize, vec2(0.0), vec2(1.0));
  } else {
    centered = fragCoord - safeSize * 0.5;
    uv = clamp(fragCoord / safeSize, vec2(0.0), vec2(1.0));
  }

  float r = clamp(uRadiusPx, 0.0, min(halfSize.x, halfSize.y));
  float dist = roundedBoxSdf(centered, halfSize, r);
  float distIn = max(-dist, 0.0);

  // Generous organic bevel wrapping capsules and the circular Search lens.
  float minHalf = min(halfSize.x, halfSize.y);
  float bevelPx = clamp(
      uBevelWidthDp * dpr,
      6.0 * dpr,
      max(minHalf * 0.85, 6.0 * dpr));
  // Normalized bevel coordinate: 0.0 at inner plateau, 1.0 at outer perimeter.
  float uBevel = clamp(1.0 - distIn / bevelPx, 0.0, 1.0);

  // 1) Convex crystal interior micro-magnification (razor-sharp 1-fetch warp).
  //    Isotropic on circles and central region of pills; gently bounded near
  //    far horizontal ends of wide pills to keep scrolling artwork natural.
  float mag = clamp(uMagnification, 0.0, 0.25);
  float magScale = mag / (1.0 + mag);
  vec2 domeCoord = vec2(
      clamp(centered.x, -minHalf * 2.2, minHalf * 2.2) * 0.55 + centered.x * 0.45,
      centered.y);
  vec2 totalOffsetPx = -domeCoord * magScale;

  vec2 normal = vec2(0.0, -1.0);
  float lensProfile = 0.0;

  // 2) Organic Snell-inspired water/glass meniscus bevel refraction via ∇SDF.
  if (uBevel > 0.002) {
    normal = roundedBoxNormal(centered, halfSize, r);
    // C1-continuous at inner bevel (uBevel = 0), steep optical bend at rim.
    float snellCurve =
        (uBevel * uBevel) / sqrt(max(1.0 - 0.86 * uBevel * uBevel, 0.14));
    lensProfile = clamp(snellCurve / 2.6726, 0.0, 1.0);
    float maxSafeRefractPx = min(uRefractDp * dpr, minHalf * 0.72);
    totalOffsetPx += -normal * (maxSafeRefractPx * lensProfile);
  }

  vec2 baseUv = clamp(uv + totalOffsetPx / uvExtent, vec2(0.001), vec2(0.999));

  // 3) Crisp sampling + clean prismatic dispersion strictly on the outer lip.
  vec4 sampled;
  if (uBevel > 0.002) {
    float chromaWeight = lensProfile * uBevel * uBevel;
    if (uChromaDp > 0.01 && chromaWeight > 0.006) {
      vec2 chromaUvOffset =
          normal * (uChromaDp * dpr * chromaWeight) / uvExtent;
      vec4 centerSample = texture(uTexture, baseUv);
      vec2 redUv = clamp(baseUv - chromaUvOffset, vec2(0.001), vec2(0.999));
      vec2 blueUv = clamp(baseUv + chromaUvOffset, vec2(0.001), vec2(0.999));
      float red = texture(uTexture, redUv).r;
      float blue = texture(uTexture, blueUv).b;
      sampled = vec4(red, centerSample.g, blue, centerSample.a);
    } else {
      sampled = texture(uTexture, baseUv);
    }
  } else {
    sampled = texture(uTexture, baseUv);
  }

  float alpha = clamp(sampled.a, 0.0, 1.0);
  vec3 rgb = alpha > 0.0001 ? clamp(sampled.rgb / alpha, 0.0, 1.0) : vec3(0.0);

  // Rec.709 luminance-preserving saturation + selective vibrance (no gray lift).
  rgb = applyVibrancy(rgb, uSaturation, uVibrance);
  float bgLuma = dot(rgb, vec3(0.2126, 0.7152, 0.0722));

  // Minimal crystalline tint (zero milky veil).
  float localY = clamp((centered.y + halfSize.y) / max(widgetSize.y, 1.0), 0.0, 1.0);
  float effectiveTintAlpha = clamp(
      uTintAlpha * mix(0.85, 1.15, localY),
      0.0,
      0.78);
  rgb = mix(rgb, uTintRgb, effectiveTintAlpha);

  float mirror = clamp(uMirrorReflectivity, 0.0, 1.5);

  // 4) Fine internal diagonal specular sweep (polished crystal glint).
  //    Strictly narrow ribbon so the optical center remains completely clear.
  if (mirror > 0.005) {
    vec2 normP = centered / max(halfSize, vec2(1.0));
    float diag = normP.x * 0.48 + normP.y * 0.88;
    float primaryGlint = exp(-pow((diag + 0.36) / 0.13, 2.0));
    float secondaryGlint = exp(-pow((diag + 0.08) / 0.055, 2.0)) * 0.48;
    float upperFade = smoothstep(0.95, -0.55, normP.y);
    float interiorMask = 0.70 + 0.30 * uBevel;
    float glintStrength =
        (primaryGlint + secondaryGlint) * upperFade * interiorMask;
    float glintBase = mix(0.052, 0.085, uIsLightTheme);
    float glintAlpha = clamp(glintStrength * glintBase * mirror, 0.0, 0.16);
    vec3 glintColor = mix(vec3(0.94, 0.97, 1.0), vec3(1.0), uIsLightTheme);
    rgb = mix(rgb, glintColor, glintAlpha);
  }

  // 5) Mirror-like grazing Fresnel reflections + selective top-left /
  //    bottom-right specular arcs along the curved bevel.
  if (uBevel > 0.002) {
    float rimStrokePx = max(1.25 * dpr, 1.2);
    float rimBand = 1.0 - smoothstep(0.0, rimStrokePx, distIn);

    float cosTheta = sqrt(max(1.0 - 0.94 * uBevel * uBevel, 0.06));
    float fresnel = clamp(pow(1.0 - cosTheta, 3.0) / 0.56, 0.0, 1.0);
    float innerMeniscusBand =
        (1.0 - smoothstep(0.0, bevelPx * 0.50, distIn)) * (1.0 - rimBand * 0.35);

    vec2 keyLight = normalize(vec2(-0.62, -0.78));
    vec2 counterLight = normalize(vec2(0.62, 0.78));
    vec2 topRimLight = vec2(0.0, -1.0);

    float keyDot = max(dot(normal, keyLight), 0.0);
    float counterDot = max(dot(normal, counterLight), 0.0);
    float topDot = max(dot(normal, topRimLight), 0.0);

    float keyBroad = keyDot * keyDot;
    float keyMirror = keyBroad * keyBroad;
    float counterMirror = pow(counterDot, 4.5);
    float topLipMirror = topDot * topDot * topDot;

    float rimDirectional =
        0.20 + 0.80 * keyBroad + 0.52 * counterMirror + 0.28 * topLipMirror;
    float mirrorArcs =
        0.18 + 0.92 * keyMirror + 0.68 * counterMirror + 0.36 * topLipMirror;

    float contrastBoost = mix(
        mix(1.18, 0.76, bgLuma),
        mix(1.10, 0.68, bgLuma),
        uIsLightTheme);

    float baseRimSpec = rimBand * rimDirectional * uRimIntensity * contrastBoost;
    float mirrorBevelSpec =
        fresnel * mirrorArcs * mirror * 0.52 * contrastBoost;
    float innerCausticSpec = innerMeniscusBand *
        (0.24 + 0.76 * keyBroad) *
        uInnerCaustic *
        (0.55 + 0.45 * mirror);

    float totalSpec = clamp(
        baseRimSpec + mirrorBevelSpec + innerCausticSpec,
        0.0,
        0.96);

    // Environment-coupled mirror highlight (polished crystal reflection).
    vec3 reflectedEnv = clamp(rgb * 1.45 + vec3(0.32), 0.0, 1.0);
    vec3 mirrorColor = mix(
        reflectedEnv,
        vec3(0.99, 0.995, 1.0),
        mix(0.72, 0.86, uIsLightTheme));
    rgb = mix(rgb, mirrorColor, totalSpec);

    // Delicate cool-platinum crystalline hairline on bright Light-mode backdrops
    // (avoids muddy/heavy dark outlines over pure white surfaces).
    if (uIsLightTheme > 0.5) {
      float brightMask = smoothstep(0.76, 0.95, bgLuma);
      float platinumRim = rimBand * (1.0 - keyBroad * 0.72) * brightMask * 0.085;
      rgb = mix(rgb, vec3(0.46, 0.49, 0.56), platinumRim);
    }
  }

  fragColor = vec4(rgb * alpha, alpha);
}
