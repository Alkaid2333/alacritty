#ifdef GLES2_RENDERER
attribute vec2 corner;
varying mediump vec2 uv;
#else
layout(location = 0) in vec2 corner;
out vec2 uv;
#endif

uniform vec4 bounds;

void main() {
    uv = corner;
    gl_Position = vec4(bounds.xy + corner * bounds.zw, 0.0, 1.0);
}
