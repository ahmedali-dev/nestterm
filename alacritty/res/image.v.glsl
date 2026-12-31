#if defined(GLES2_RENDERER)
attribute vec2 aPos;
attribute vec2 aUv;
varying mediump vec2 uv;
#else
in vec2 aPos;
in vec2 aUv;
out vec2 uv;
#endif

void main() {
    uv = aUv;
    gl_Position = vec4(aPos, 0.0, 1.0);
}
