#version 430
// 同一台摄影机拍摄声谱环与键盘。坐标以成片像素为单位，Y 轴向下。
uniform vec2 center;
uniform float zoom, beat, pulse, keyDepth;
uniform vec3 turn;
uniform int keyboard;
uniform sampler2D legends;
out vec4 pixel;

mat2 spin(float a) {
    float c = cos(a), s = sin(a);
    return mat2(c,s,-s,c);
}

vec3 rotate(vec3 p) {
    p.xy = spin(turn.z) * p.xy;
    p.yz = spin(turn.x) * p.yz;
    p.xz = spin(turn.y) * p.xz;
    return p;
}

vec3 studio(vec3 d) {
    d.xz = spin(0.54 + 0.105 * beat) * d.xz;
    float h = d.y + 0.23 * d.x;
    vec3 base = mix(vec3(0.028,0.044,0.087), vec3(0.62,0.71,0.86), smoothstep(-0.5,0.79,h));
    // 大柔光箱、窄条灯、黑旗和蓝色反光板。
    base *= 0.11 + 0.89 * smoothstep(0.08,0.17,abs(h - 0.23));
    base += vec3(0.84,0.92,1.0) * (1.0-smoothstep(0.065,0.11,abs(h+0.29)));
    base += 1.5 * (1.0-smoothstep(0.11,0.17,abs(d.x - d.z * 0.5 + 0.2))) * smoothstep(-0.5,0.02,d.y);
    base += 1.05 * (1.0-smoothstep(0.01,0.027,abs(h-0.41)));
    base = mix(base,vec3(0.02,0.11,1.1), 1.0-smoothstep(0.07,0.32,abs(h+0.61)));
    return base;
}

float rounded(vec3 p, vec3 bounds, float r) {
    vec3 d = abs(p) - bounds + r;
    return min(0.0,max(max(d.x,d.y),d.z)) + length(max(d,0.0)) - r;
}

const float stepAngle = 6.28318530718 / 72.;
float arc(vec3 p, out float index, bool march) {
    index = 0.;
    float radius = length(p.xy);
    if (radius > 1.58 || radius < 0.42 || abs(p.z) > 0.64)
        return max(abs(radius-1.0)-0.565, abs(p.z)-0.625);
    float u = atan(p.y,p.x) / stepAngle;
    index = round(u);
    float a = index * stepAngle;
    vec2 q = vec2(radius-1.,p.z-0.17*sin(3.*a - beat*0.53));
    q = spin(0.83*sin(a*2.+0.38*beat)+0.45) * q;
    float v = 0.5 + 0.24*sin(5.*a+beat*0.93)+0.17*cos(12.*a-beat)+0.09*sin(a*29.+beat*1.8);
    float height = 0.145 + (0.235 + 0.122*pulse)*v;
    // 延伸至扇区边界时只走到下一根金属片，避免掠射角穿模。
    float gap = abs(u - index) * stepAngle * radius;
    float sep = stepAngle * radius * 0.5;
    float d = rounded(vec3(q,gap),vec3(height,0.106+0.055*v,sep*0.70),0.017);
    return march ? min(d, sep*1.30-gap) : d;
}

// 从左侧的长键开始逐行错位，字母键保持标准方形。
vec3 keyCoord(vec3 p, out vec2 id, out float width) {
    id.y = round(p.y);
    float left = -0.94;
    float first = id.y == 0. ? 1.88 : id.y == 1. ? 1.55 : id.y == -1. ? 2.3 : 1.25;
    id.x = max(0.,1.+floor(p.x-left-first));
    width = id.x == 0. ? first : 1.;
    float x = left + (id.x == 0. ? first*0.5 : first+id.x-0.5);
    return vec3(p.x-x, p.y-id.y, p.z + (id == vec2(0.) ? keyDepth : 0.));
}

float field(vec3 p) {
    if (keyboard == 0) {
        float i;
        return arc(p,i,true);
    }
    vec2 id;
    float width;
    vec3 q = keyCoord(p,id,width);
    float taper = 0.095 * clamp(q.z + 0.28,0.,0.58);
    q.z += 0.032 - 0.027 * q.x*q.x - 0.08*q.y*q.y;
    float key = rounded(q,vec3(0.5*width-0.022-taper,0.48-taper,0.285),0.085);
    // 按键下沉时用相邻键边界限制步长，避免从键帽跳进上一行的侧壁。
    float boundary = min(0.5-abs(q.y),0.5*width-abs(q.x));
    if (id.x == 0. && q.x < 0.) boundary = 0.5-abs(q.y);
    return min(min(p.z+0.36,key), max(p.z-0.32, boundary+0.02));
}

vec3 normalAt(vec3 p) {
    vec2 e = vec2(0.00075,0);
    return normalize(vec3(field(p+e.xyy)-field(p-e.xyy),
                          field(p+e.yxy)-field(p-e.yxy),
                          field(p+e.yyx)-field(p-e.yyx)));
}

vec3 keyLight(vec3 p, vec3 n, vec3 reflection, float fresnel) {
    vec2 id;
    float width;
    vec3 q = keyCoord(p,id,width);
    if (p.z < -0.35) {
        float rim = smoothstep(-1.13,-1.08,p.x);
        return mix(vec3(0.075,0.108,0.19),vec3(0.54,0.60,0.7),rim);
    }
    float lit = clamp(dot(n,normalize(vec3(-0.46,0.5,0.8))),0.,1.);
    vec3 base = id == vec2(0.) ? vec3(0.81,1.,0.14) : vec3(0.88,0.90,0.95);
    vec2 uv = (vec2(q.x*0.5,-q.y)+0.5 + mod(id + vec2(0.,2.), 5.))/5.;
    base = mix(base,vec3(0.025,0.04,0.08),texture(legends,uv).r * smoothstep(0.6,0.8,n.z));
    return base * (0.56+0.51*lit) + studio(reflection)*(0.034+0.20*fresnel);
}

vec4 expose(vec2 uv) {
    vec3 origin = rotate(vec3(0.,0.,4.35));
    vec3 ray = normalize(rotate(vec3(uv.x,-uv.y,-4.35)));
    float t = keyboard == 0 ? 2.6 : (0.35-origin.z)/ray.z;
    vec3 p;
    bool hit = false;
    for (int i=0; i<160; ++i) {
        p = origin + t * ray;
        float d = field(p);
        if (d < 0.00045) { hit = true; break; }
        t += d * 0.91;
        if (t > 8.) break;
    }
    if (!hit) return vec4(0.);
    vec3 n = normalAt(p);
    vec3 reflection = reflect(ray,n);
    float f = pow(1.-max(0.,dot(-ray,n)),4.);
    float occ = 0.;
    for(int i=1; i<5; ++i) {
        float h = 0.012 * float(i*i);
        float j;
        vec3 at = p+h*n;
        occ += max(0.,1.-(keyboard == 1 ? field(at) : arc(at,j,false))/h);
    }
    vec3 col;
    if (keyboard == 1) {
        col = keyLight(p,n,reflection,f);
    } else {
        float j;
        arc(p,j,false);
        vec3 metal = studio(reflection);
        col = 0.09 + 1.14*metal + 0.20*f;
        if (mod(j,18.) < 3.) col = vec3(0.045,0.21,1.05)*(0.93+0.24*n.z)+metal*(0.20+f*0.52);
        if (mod(j,36.) == 10.) col = vec3(0.84,1.05,0.08) * (1.+0.09*n.y)+metal*0.10;
    }
    if (keyboard == 1 && p.z < -0.35) occ = 0.;
    return vec4(col * clamp(1.-0.22*occ,0.19,1.),1.);
}

void main() {
    vec2 p = gl_FragCoord.xy - center;
    vec4 col = vec4(0.);
    for (int i=0; i<4; i++){
        vec2 offset = vec2(float((i*2+i/2+1)%4),float(i)) * 0.25 - 0.375;
        col += 0.25 * expose((p + offset) / zoom);
    }
    pixel = col;
}
