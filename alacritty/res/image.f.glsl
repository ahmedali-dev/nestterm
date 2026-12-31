#if defined(GLES2_RENDERER)
precision mediump float;
varying mediump vec2 uv;
#define FRAG_COLOR gl_FragColor
#define SAMPLE texture2D
#else
in vec2 uv;
out vec4 FragColor;
#define FRAG_COLOR FragColor
#define SAMPLE texture
#endif

uniform sampler2D image;
uniform float opacity;

void main() {
    vec4 color = SAMPLE(image, uv);
    FRAG_COLOR = vec4(color.rgb, color.a * opacity);
}
