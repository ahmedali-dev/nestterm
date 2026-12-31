#if defined(GLES2_RENDERER)
attribute vec2 aPos;
attribute vec4 aColor;
attribute vec4 aRect;
attribute float aRadius;

varying mediump vec4 color;
varying mediump vec4 rectBounds;
varying mediump float radius;
#else
layout (location = 0) in vec2 aPos;
layout (location = 1) in vec4 aColor;
layout (location = 2) in vec4 aRect;
layout (location = 3) in float aRadius;

flat out vec4 color;
flat out vec4 rectBounds;
flat out float radius;
#endif

void main() {
    color = aColor;
    rectBounds = aRect;
    radius = aRadius;
    gl_Position = vec4(aPos.x, aPos.y, 0.0, 1.0);
}
