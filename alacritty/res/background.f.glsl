#ifdef GLES2_RENDERER
precision mediump float;
varying mediump vec2 uv;
#define SAMPLE texture2D
#define output_color gl_FragColor
#else
in vec2 uv;
out vec4 output_color;
#define SAMPLE texture
#endif

uniform sampler2D wallpaper_texture;
uniform vec2 blur;
uniform float brightness;
uniform float opacity;
uniform vec4 tint;

void main() {
    vec4 color = SAMPLE(wallpaper_texture, uv);
    if (blur.x > 0.0) {
        vec2 x = vec2(blur.x, 0.0);
        vec2 y = vec2(0.0, blur.y);
        color = (4.0 * color
            + 2.0 * (SAMPLE(wallpaper_texture, uv - x) + SAMPLE(wallpaper_texture, uv + x)
                   + SAMPLE(wallpaper_texture, uv - y) + SAMPLE(wallpaper_texture, uv + y))
            + SAMPLE(wallpaper_texture, uv - x - y) + SAMPLE(wallpaper_texture, uv + x - y)
            + SAMPLE(wallpaper_texture, uv - x + y) + SAMPLE(wallpaper_texture, uv + x + y))
            / 16.0;
    }
    color.rgb = mix(color.rgb * brightness, tint.rgb * color.a, tint.a);
    output_color = color * opacity;
}
