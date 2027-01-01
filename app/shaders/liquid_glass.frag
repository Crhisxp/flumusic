#include <flutter/runtime_effect.glsl>

uniform vec2 uSize;
uniform float uRadius;
uniform float uStrength;
uniform sampler2D uTexture;

out vec4 fragColor;

float roundedBoxSdf(vec2 p, vec2 halfSize, float radius) {
  vec2 q = abs(p) - halfSize + vec2(radius);
  return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

void main() {
  vec2 fragCoord = FlutterFragCoord().xy;
  vec2 safeSize = max(uSize, vec2(1.0));
  vec2 uv = clamp(fragCoord / safeSize, vec2(0.0), vec2(1.0));

  vec2 halfSize = safeSize * 0.5;
  vec2 centered = fragCoord - halfSize;
  float r = min(uRadius, min(halfSize.x, halfSize.y));
  float dist = roundedBoxSdf(centered, halfSize, r);

  // Subtle perimeter-only lens refraction (zero distortion in interior text/icons).
  float rimWidth = clamp(min(halfSize.x, halfSize.y) * 0.42, 6.0, 18.0);
  float edgeBand = 1.0 - smoothstep(-rimWidth, 0.0, -dist);
  float strength = clamp(uStrength, 0.0, 1.0) * edgeBand;

  vec2 dir = length(centered) > 0.0001 ? normalize(centered) : vec2(0.0);
  vec2 pixelStep = dir / safeSize;

  float refractPx = 2.6 * strength;
  float chromaPx = 0.75 * strength;

  vec2 baseUv = clamp(uv - pixelStep * refractPx, vec2(0.0), vec2(1.0));
  vec2 redUv = clamp(baseUv - pixelStep * chromaPx, vec2(0.0), vec2(1.0));
  vec2 blueUv = clamp(baseUv + pixelStep * chromaPx, vec2(0.0), vec2(1.0));

  vec4 greenSample = texture(uTexture, baseUv);
  float red = texture(uTexture, redUv).r;
  float blue = texture(uTexture, blueUv).b;

  fragColor = vec4(red, greenSample.g, blue, greenSample.a);
}
