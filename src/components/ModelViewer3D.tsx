import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { TGALoader } from 'three/examples/jsm/loaders/TGALoader.js';
import type { Preview3dMeshPayload, Preview3dSubmesh, Preview3dVertexDiff } from '../types/models';

export interface CameraSyncPose {
  position: [number, number, number];
  target: [number, number, number];
}

export type ShadingMode = 'mmd' | 'standard' | 'clay';
export type CameraPresetView = 'front' | 'back' | 'left' | 'right' | 'reset';

export interface CameraPresetCommand {
  view: CameraPresetView;
  seq: number;
}

interface ModelViewer3DProps {
  mesh: Preview3dMeshPayload;
  overlayMesh?: Preview3dMeshPayload | null;
  vertexDiff?: Preview3dVertexDiff | null;
  wireframe: boolean;
  showBones: boolean;
  showRigidBodies: boolean;
  showHeatmap: boolean;
  shadingMode?: ShadingMode;
  showOutline?: boolean;
  cameraPreset?: CameraPresetCommand | null;
  hiddenMaterials: Record<string, boolean>;
  externalCamera?: CameraSyncPose | null;
  onCameraChange?: (pose: CameraSyncPose) => void;
  label?: string;
}

const MMD_VERTEX_SHADER = /* glsl */ `
  varying vec2 vUv;
  varying vec3 vWorldNormal;
  varying vec3 vViewNormal;
  varying vec3 vViewPos;

  void main() {
    vUv = uv;
    vWorldNormal = normalize(mat3(modelMatrix) * normal);
    vViewNormal = normalize(normalMatrix * normal);
    vec4 mvPos = modelViewMatrix * vec4(position, 1.0);
    vViewPos = -mvPos.xyz;
    gl_Position = projectionMatrix * mvPos;
  }
`;

const MMD_FRAGMENT_SHADER = /* glsl */ `
  uniform vec4 uDiffuse;
  uniform vec3 uAmbient;
  uniform vec3 uSpecular;
  uniform float uSpecularPower;
  uniform float uHasMap;
  uniform sampler2D uMap;
  uniform float uHasToonMap;
  uniform sampler2D uToonMap;
  uniform float uHasSphereMap;
  uniform sampler2D uSphereMap;
  uniform int uSphereMode;
  uniform vec3 uLightDir;
  uniform float uAlphaTest;

  varying vec2 vUv;
  varying vec3 vWorldNormal;
  varying vec3 vViewNormal;
  varying vec3 vViewPos;

  void main() {
    vec4 texColor = uHasMap > 0.5 ? texture2D(uMap, vUv) : vec4(1.0);
    float alpha = texColor.a * uDiffuse.a;
    if (alpha < uAlphaTest) discard;

    vec3 N = normalize(vWorldNormal);
    vec3 VN = normalize(vViewNormal);
    if (!gl_FrontFacing) {
      N = -N;
      VN = -VN;
    }

    vec3 L = normalize(uLightDir);
    vec3 V = normalize(vViewPos);

    // Classic MMD luminous diffuse + ambient color mix in sRGB space
    vec3 baseMat = clamp(uAmbient + uDiffuse.rgb * 0.62, 0.0, 1.0);
    vec3 color = baseMat * texColor.rgb;

    // MMD Sphere / MatCap mapping (.sph multiply = 1, .spa add = 2)
    if (uHasSphereMap > 0.5 && (uSphereMode == 1 || uSphereMode == 2)) {
      vec2 spUv = vec2(VN.x * 0.5 + 0.5, 0.5 - VN.y * 0.5);
      vec3 spColor = texture2D(uSphereMap, clamp(spUv, 0.005, 0.995)).rgb;
      if (uSphereMode == 1) {
        color *= spColor;
      } else if (uSphereMode == 2) {
        color += spColor * 0.82;
      }
    }

    // MMD Toon shading ramp (top v=0 is bright, bottom v=1 is shadow)
    float ndotl = dot(N, L);
    vec3 toonColor;
    if (uHasToonMap > 0.5) {
      float toonV = clamp(0.5 - ndotl * 0.5, 0.02, 0.98);
      toonColor = texture2D(uToonMap, vec2(0.5, toonV)).rgb;
    } else {
      float cel = smoothstep(-0.16, 0.14, ndotl);
      toonColor = mix(vec3(0.76, 0.78, 0.85), vec3(1.0), cel);
    }
    color *= toonColor;

    // Blinn-Phong specular highlight
    if (uSpecularPower > 0.5) {
      vec3 viewLightDir = normalize(vec3(0.28, 0.55, 0.78));
      vec3 H = normalize(viewLightDir + V);
      float spec = pow(max(dot(VN, H), 0.0), max(uSpecularPower, 1.0));
      color += uSpecular * spec * 0.42 * step(-0.05, ndotl);
    }

    // Subtle studio rim light so dark hair/outfits separate cleanly from backdrop
    float rim = pow(1.0 - max(dot(VN, V), 0.0), 3.2) * 0.13;
    color += vec3(0.80, 0.89, 1.0) * rim;

    gl_FragColor = vec4(clamp(color, 0.0, 1.0), alpha);
  }
`;

const OUTLINE_VERTEX_SHADER = /* glsl */ `
  uniform float uEdgeThickness;

  void main() {
    vec3 displaced = position + normalize(normal) * uEdgeThickness;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(displaced, 1.0);
  }
`;

const OUTLINE_FRAGMENT_SHADER = /* glsl */ `
  uniform vec4 uEdgeColor;

  void main() {
    if (uEdgeColor.a < 0.01) discard;
    gl_FragColor = uEdgeColor;
  }
`;

function createDummyTexture(): THREE.DataTexture {
  const tex = new THREE.DataTexture(new Uint8Array([255, 255, 255, 255]), 1, 1, THREE.RGBAFormat);
  tex.needsUpdate = true;
  return tex;
}

interface TextureLoadOptions {
  isTga: boolean;
  srgb: boolean;
  clampToEdge: boolean;
}

function loadCachedTexture(
  cache: Map<string, THREE.Texture>,
  url: string,
  opts: TextureLoadOptions,
  onReady: (tex: THREE.Texture) => void,
) {
  const key = `${url}|${opts.srgb ? 'srgb' : 'lin'}|${opts.clampToEdge ? 'clamp' : 'rep'}|${opts.isTga ? 'tga' : 'img'}`;
  const existing = cache.get(key);
  if (existing) {
    onReady(existing);
    return;
  }

  const configure = (tex: THREE.Texture) => {
    // PMX uses DirectX top-left UV origin -> flipY must be false!
    tex.flipY = false;
    tex.wrapS = opts.clampToEdge ? THREE.ClampToEdgeWrapping : THREE.RepeatWrapping;
    tex.wrapT = opts.clampToEdge ? THREE.ClampToEdgeWrapping : THREE.RepeatWrapping;
    tex.colorSpace = opts.srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
    tex.needsUpdate = true;
    cache.set(key, tex);
    onReady(tex);
  };

  try {
    if (opts.isTga) {
      const tgaLoader = new TGALoader();
      tgaLoader.load(
        url,
        (tex) => configure(tex),
        undefined,
        () => {
          // Graceful fallback on texture error
        },
      );
    } else {
      const loader = new THREE.TextureLoader();
      loader.setCrossOrigin('anonymous');
      loader.load(
        url,
        (tex) => configure(tex),
        undefined,
        () => {
          // Graceful fallback on texture error
        },
      );
    }
  } catch {
    // Graceful fallback in non-browser / restricted environments
  }
}

function isTgaPath(pathOrUrl: string | null | undefined): boolean {
  if (!pathOrUrl) return false;
  return /\.tga(\?.*)?$/i.test(pathOrUrl);
}

/**
 * Converts a PMX submesh from DirectX Left-Handed coordinates (-Z front, clockwise winding)
 * into Three.js Right-Handed coordinates (+Z front, counter-clockwise winding) consistently
 * across positions, normals, and triangle indices.
 */
function buildSubmeshGeometry(
  sub: Preview3dSubmesh,
  convertPmxLhToRh: boolean,
): THREE.BufferGeometry {
  const geometry = new THREE.BufferGeometry();
  const vertCount = Math.floor(sub.positions.length / 3);

  const positions = new Float32Array(sub.positions.length);
  for (let i = 0; i < sub.positions.length; i += 3) {
    positions[i] = sub.positions[i];
    positions[i + 1] = sub.positions[i + 1];
    positions[i + 2] = convertPmxLhToRh ? -sub.positions[i + 2] : sub.positions[i + 2];
  }
  geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));

  if (sub.indices && sub.indices.length > 0) {
    const indices = new Uint32Array(sub.indices.length);
    if (convertPmxLhToRh) {
      for (let i = 0; i + 2 < sub.indices.length; i += 3) {
        indices[i] = sub.indices[i];
        indices[i + 1] = sub.indices[i + 2];
        indices[i + 2] = sub.indices[i + 1];
      }
    } else {
      for (let i = 0; i < sub.indices.length; i += 1) {
        indices[i] = sub.indices[i];
      }
    }
    geometry.setIndex(new THREE.BufferAttribute(indices, 1));
  }

  if (sub.normals && sub.normals.length === sub.positions.length) {
    const normals = new Float32Array(sub.normals.length);
    for (let i = 0; i < sub.normals.length; i += 3) {
      normals[i] = sub.normals[i];
      normals[i + 1] = sub.normals[i + 1];
      normals[i + 2] = convertPmxLhToRh ? -sub.normals[i + 2] : sub.normals[i + 2];
    }
    geometry.setAttribute('normal', new THREE.BufferAttribute(normals, 3));
  } else {
    geometry.computeVertexNormals();
  }

  if (sub.uvs && sub.uvs.length === vertCount * 2) {
    geometry.setAttribute('uv', new THREE.Float32BufferAttribute(sub.uvs, 2));
  }

  return geometry;
}

function buildGroupFromPayload(
  payload: Preview3dMeshPayload,
  opts: {
    wireframe: boolean;
    showHeatmap: boolean;
    shadingMode: ShadingMode;
    showOutline: boolean;
    vertexDiff?: Preview3dVertexDiff | null;
    hiddenMaterials: Record<string, boolean>;
    isGhostOverlay?: boolean;
    textureCache: Map<string, THREE.Texture>;
    dummyTexture: THREE.DataTexture;
    outlineUnitScale: number;
  },
): THREE.Group {
  const group = new THREE.Group();
  const convertPmx = payload.format === 'pmx';
  let runningVertexOffset = 0;

  for (const sub of payload.submeshes) {
    const vertCount = Math.floor(sub.positions.length / 3);
    if (opts.hiddenMaterials[sub.materialName] || vertCount === 0) {
      runningVertexOffset += vertCount;
      continue;
    }

    const geometry = buildSubmeshGeometry(sub, convertPmx);

    const useHeatmap =
      !opts.isGhostOverlay &&
      opts.showHeatmap &&
      Boolean(opts.vertexDiff?.topologyMatched) &&
      Array.isArray(opts.vertexDiff?.vertexMask);

    if (useHeatmap && opts.vertexDiff?.vertexMask) {
      const colors = new Float32Array(vertCount * 3);
      for (let i = 0; i < vertCount; i += 1) {
        const maskVal = opts.vertexDiff.vertexMask[runningVertexOffset + i] ?? 0;
        if (maskVal >= 2) {
          // Position changed -> vivid rose-red
          colors[i * 3] = 0.96;
          colors[i * 3 + 1] = 0.25;
          colors[i * 3 + 2] = 0.37;
        } else if (maskVal === 1) {
          // Weight changed -> warm amber
          colors[i * 3] = 0.96;
          colors[i * 3 + 1] = 0.72;
          colors[i * 3 + 2] = 0.26;
        } else {
          // Unchanged -> cool studio slate
          colors[i * 3] = 0.38;
          colors[i * 3 + 1] = 0.45;
          colors[i * 3 + 2] = 0.56;
        }
      }
      geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3));
    }

    const [r, g, b, a] = sub.diffuse ?? [0.85, 0.85, 0.88, 1];
    const [ar, ag, ab] = sub.ambient ?? [0.45, 0.45, 0.48];
    const [sr, sg, sb] = sub.specular ?? [0.15, 0.15, 0.15];
    const specPower = sub.specularPower ?? 5.0;
    const isSemiTransparent = a < 0.98;
    const side = sub.doubleSided !== false ? THREE.DoubleSide : THREE.FrontSide;

    let material: THREE.Material;

    if (opts.isGhostOverlay) {
      material = new THREE.MeshStandardMaterial({
        color: new THREE.Color('#38BDF8'),
        transparent: true,
        opacity: 0.32,
        wireframe: true,
        depthWrite: false,
      });
    } else if (useHeatmap || opts.shadingMode === 'clay') {
      material = new THREE.MeshStandardMaterial({
        color: useHeatmap ? new THREE.Color('#FFFFFF') : new THREE.Color(r, g, b),
        vertexColors: useHeatmap,
        roughness: 0.56,
        metalness: 0.08,
        wireframe: opts.wireframe,
        transparent: isSemiTransparent,
        opacity: Math.max(0.15, a),
        depthWrite: !isSemiTransparent,
        side,
      });
    } else if (opts.shadingMode === 'standard') {
      const stdMat = new THREE.MeshStandardMaterial({
        color: sub.textureUrl ? new THREE.Color('#FFFFFF') : new THREE.Color(r, g, b),
        roughness: Math.max(0.2, Math.min(0.85, 1.0 - Math.min(specPower, 60) / 80)),
        metalness: 0.05,
        wireframe: opts.wireframe,
        transparent: isSemiTransparent,
        opacity: Math.max(0.05, a),
        alphaTest: isSemiTransparent ? 0.01 : 0.15,
        depthWrite: !isSemiTransparent,
        side,
      });
      if (sub.textureUrl) {
        loadCachedTexture(
          opts.textureCache,
          sub.textureUrl,
          { isTga: isTgaPath(sub.texturePath || sub.textureUrl), srgb: true, clampToEdge: false },
          (tex) => {
            stdMat.map = tex;
            stdMat.needsUpdate = true;
          },
        );
      }
      material = stdMat;
    } else {
      // Genuine MMD Toon + SPA/SPH + Albedo ShaderMaterial
      const mmdMat = new THREE.ShaderMaterial({
        vertexShader: MMD_VERTEX_SHADER,
        fragmentShader: MMD_FRAGMENT_SHADER,
        uniforms: {
          uDiffuse: { value: new THREE.Vector4(r, g, b, a) },
          uAmbient: { value: new THREE.Vector3(ar, ag, ab) },
          uSpecular: { value: new THREE.Vector3(sr, sg, sb) },
          uSpecularPower: { value: specPower },
          uHasMap: { value: 0.0 },
          uMap: { value: opts.dummyTexture },
          uHasToonMap: { value: 0.0 },
          uToonMap: { value: opts.dummyTexture },
          uHasSphereMap: { value: 0.0 },
          uSphereMap: { value: opts.dummyTexture },
          uSphereMode: { value: sub.sphereMode ?? 0 },
          uLightDir: { value: new THREE.Vector3(0.35, 0.62, 0.72).normalize() },
          uAlphaTest: { value: isSemiTransparent ? 0.01 : 0.15 },
        },
        wireframe: opts.wireframe,
        transparent: isSemiTransparent,
        depthWrite: !isSemiTransparent,
        side,
      });

      if (sub.textureUrl) {
        loadCachedTexture(
          opts.textureCache,
          sub.textureUrl,
          { isTga: isTgaPath(sub.texturePath || sub.textureUrl), srgb: false, clampToEdge: false },
          (tex) => {
            mmdMat.uniforms.uMap.value = tex;
            mmdMat.uniforms.uHasMap.value = 1.0;
          },
        );
      }
      if (sub.toonTextureUrl) {
        loadCachedTexture(
          opts.textureCache,
          sub.toonTextureUrl,
          { isTga: isTgaPath(sub.toonTexturePath || sub.toonTextureUrl), srgb: false, clampToEdge: true },
          (tex) => {
            mmdMat.uniforms.uToonMap.value = tex;
            mmdMat.uniforms.uHasToonMap.value = 1.0;
          },
        );
      }
      if (sub.sphereTextureUrl && (sub.sphereMode === 1 || sub.sphereMode === 2)) {
        loadCachedTexture(
          opts.textureCache,
          sub.sphereTextureUrl,
          { isTga: isTgaPath(sub.sphereTexturePath || sub.sphereTextureUrl), srgb: false, clampToEdge: true },
          (tex) => {
            mmdMat.uniforms.uSphereMap.value = tex;
            mmdMat.uniforms.uHasSphereMap.value = 1.0;
          },
        );
      }
      material = mmdMat;
    }

    const meshObj = new THREE.Mesh(geometry, material);
    meshObj.name = sub.materialName;
    if (isSemiTransparent) {
      meshObj.renderOrder = 2;
    }
    group.add(meshObj);

    // Optional MMD back-face extruded outline pass for edgeEnabled materials
    if (
      !opts.isGhostOverlay &&
      !useHeatmap &&
      !opts.wireframe &&
      opts.shadingMode === 'mmd' &&
      opts.showOutline &&
      sub.edgeEnabled &&
      (sub.edgeScale ?? 0) > 0 &&
      (sub.edgeColor?.[3] ?? 1) > 0.01 &&
      !isSemiTransparent
    ) {
      const [er, eg, eb, ea] = sub.edgeColor ?? [0.12, 0.1, 0.14, 1];
      const outlineMat = new THREE.ShaderMaterial({
        vertexShader: OUTLINE_VERTEX_SHADER,
        fragmentShader: OUTLINE_FRAGMENT_SHADER,
        uniforms: {
          uEdgeThickness: {
            value: Math.min(opts.outlineUnitScale * 2.5, (sub.edgeScale ?? 1) * opts.outlineUnitScale),
          },
          uEdgeColor: { value: new THREE.Vector4(er, eg, eb, ea) },
        },
        side: THREE.BackSide,
      });
      const outlineMesh = new THREE.Mesh(geometry, outlineMat);
      outlineMesh.name = `${sub.materialName}__outline`;
      group.add(outlineMesh);
    }

    runningVertexOffset += vertCount;
  }

  return group;
}

function buildSkeletonGroup(payload: Preview3dMeshPayload): THREE.Group {
  const group = new THREE.Group();
  if (payload.bones.length === 0) return group;
  const zSign = payload.format === 'pmx' ? -1 : 1;

  const pts: number[] = [];
  for (const bone of payload.bones) {
    pts.push(
      bone.parentPos[0],
      bone.parentPos[1],
      bone.parentPos[2] * zSign,
      bone.pos[0],
      bone.pos[1],
      bone.pos[2] * zSign,
    );
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(pts, 3));
  const mat = new THREE.LineBasicMaterial({
    color: 0x38bdf8,
    depthTest: false,
    transparent: true,
    opacity: 0.88,
  });
  const lines = new THREE.LineSegments(geo, mat);
  lines.renderOrder = 10;
  group.add(lines);
  return group;
}

function buildRigidBodiesGroup(payload: Preview3dMeshPayload): THREE.Group {
  const group = new THREE.Group();
  const convertPmx = payload.format === 'pmx';
  for (const rb of payload.rigidBodies) {
    let geo: THREE.BufferGeometry;
    const [sx, sy, sz] = rb.size;
    if (rb.shape === 'sphere') {
      geo = new THREE.SphereGeometry(Math.max(0.05, sx), 12, 10);
    } else if (rb.shape === 'capsule') {
      geo = new THREE.CapsuleGeometry(Math.max(0.05, sx), Math.max(0.05, sy), 6, 10);
    } else {
      geo = new THREE.BoxGeometry(
        Math.max(0.05, sx * 2),
        Math.max(0.05, sy * 2),
        Math.max(0.05, sz * 2),
      );
    }
    const mat = new THREE.MeshBasicMaterial({
      color: rb.physicsMode === 0 ? 0xf59e0b : 0xc084fc,
      wireframe: true,
      transparent: true,
      opacity: 0.55,
      depthTest: false,
    });
    const m = new THREE.Mesh(geo, mat);
    if (convertPmx) {
      m.position.set(rb.position[0], rb.position[1], -rb.position[2]);
      m.rotation.set(-rb.rotation[0], -rb.rotation[1], rb.rotation[2], 'YXZ');
    } else {
      m.position.set(rb.position[0], rb.position[1], rb.position[2]);
      m.rotation.set(rb.rotation[0], rb.rotation[1], rb.rotation[2]);
    }
    m.renderOrder = 11;
    group.add(m);
  }
  return group;
}

function disposeObject3D(root: THREE.Object3D) {
  const disposedGeos = new Set<THREE.BufferGeometry>();
  root.traverse((obj) => {
    const mesh = obj as THREE.Mesh;
    if (mesh.geometry && !disposedGeos.has(mesh.geometry)) {
      disposedGeos.add(mesh.geometry);
      mesh.geometry.dispose();
    }
    if (Array.isArray(mesh.material)) {
      mesh.material.forEach((m) => m.dispose());
    } else if (mesh.material) {
      mesh.material.dispose();
    }
  });
}

function computePresetPosition(
  view: CameraPresetView,
  center: THREE.Vector3,
  maxDim: number,
): THREE.Vector3 {
  const dist = maxDim * 1.55;
  switch (view) {
    case 'back':
      return new THREE.Vector3(center.x, center.y + maxDim * 0.08, center.z - dist);
    case 'left':
      return new THREE.Vector3(center.x - dist, center.y + maxDim * 0.08, center.z);
    case 'right':
      return new THREE.Vector3(center.x + dist, center.y + maxDim * 0.08, center.z);
    case 'reset':
      return new THREE.Vector3(center.x + maxDim * 0.14, center.y + maxDim * 0.08, center.z + dist);
    case 'front':
    default:
      return new THREE.Vector3(center.x, center.y + maxDim * 0.08, center.z + dist);
  }
}

export default function ModelViewer3D({
  mesh,
  overlayMesh,
  vertexDiff,
  wireframe,
  showBones,
  showRigidBodies,
  showHeatmap,
  shadingMode = 'mmd',
  showOutline = false,
  cameraPreset = null,
  hiddenMaterials,
  externalCamera,
  onCameraChange,
  label,
}: ModelViewer3DProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const cameraRef = useRef<THREE.PerspectiveCamera | null>(null);
  const controlsRef = useRef<OrbitControls | null>(null);
  const modelBoundsRef = useRef<{ center: THREE.Vector3; maxDim: number }>({
    center: new THREE.Vector3(0, 9, 0),
    maxDim: 16,
  });
  const textureCacheRef = useRef<Map<string, THREE.Texture>>(new Map());
  const applyingExternalRef = useRef(false);
  const [webglError, setWebglError] = useState<string | null>(null);

  // Dispose cached textures only on full unmount
  useEffect(() => {
    const cache = textureCacheRef.current;
    return () => {
      cache.forEach((tex) => tex.dispose());
      cache.clear();
    };
  }, []);

  // Build & manage Three.js WebGL scene
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: false });
    } catch (err) {
      setWebglError(
        err instanceof Error ? err.message : '当前浏览器环境不支持 WebGL 渲染上下文',
      );
      return;
    }

    setWebglError(null);
    const width = Math.max(container.clientWidth, 320);
    const height = Math.max(container.clientHeight, 260);
    renderer.setSize(width, height, false);
    renderer.domElement.style.width = '100%';
    renderer.domElement.style.height = '100%';
    renderer.domElement.style.display = 'block';
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.setClearColor(0x0d1016, 1);
    renderer.outputColorSpace = THREE.SRGBColorSpace;

    container.innerHTML = '';
    container.appendChild(renderer.domElement);

    const scene = new THREE.Scene();
    scene.add(new THREE.AmbientLight(0xf1f5f9, 0.85));

    const keyLight = new THREE.DirectionalLight(0xffffff, 1.15);
    keyLight.position.set(12, 20, 22);
    scene.add(keyLight);

    const fillLight = new THREE.DirectionalLight(0xc7dcff, 0.45);
    fillLight.position.set(-14, 10, 12);
    scene.add(fillLight);

    const rimLight = new THREE.DirectionalLight(0x60a5fa, 0.55);
    rimLight.position.set(-12, 14, -18);
    scene.add(rimLight);

    const grid = new THREE.GridHelper(32, 32, 0x2c364a, 0x1a202c);
    scene.add(grid);

    const dummyTexture = createDummyTexture();

    // Estimate rough height before creating outlines so outline thickness scales cleanly
    let minY = Number.POSITIVE_INFINITY;
    let maxY = Number.NEGATIVE_INFINITY;
    for (const sub of mesh.submeshes) {
      for (let i = 1; i < sub.positions.length; i += 3) {
        const y = sub.positions[i];
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
    const approxHeight =
      Number.isFinite(minY) && Number.isFinite(maxY) && maxY > minY ? maxY - minY : 16;
    const outlineUnitScale = approxHeight * 0.0014;

    const contentRoot = new THREE.Group();
    const primaryGroup = buildGroupFromPayload(mesh, {
      wireframe,
      showHeatmap,
      shadingMode,
      showOutline,
      vertexDiff,
      hiddenMaterials,
      textureCache: textureCacheRef.current,
      dummyTexture,
      outlineUnitScale,
    });
    contentRoot.add(primaryGroup);

    if (overlayMesh) {
      const ghostGroup = buildGroupFromPayload(overlayMesh, {
        wireframe: true,
        showHeatmap: false,
        shadingMode: 'clay',
        showOutline: false,
        hiddenMaterials,
        isGhostOverlay: true,
        textureCache: textureCacheRef.current,
        dummyTexture,
        outlineUnitScale,
      });
      contentRoot.add(ghostGroup);
    }

    if (showBones) {
      contentRoot.add(buildSkeletonGroup(mesh));
    }
    if (showRigidBodies) {
      contentRoot.add(buildRigidBodiesGroup(mesh));
    }
    scene.add(contentRoot);

    // Frame camera automatically in FRONT (+Z) of the converted RH model
    const box = new THREE.Box3().setFromObject(primaryGroup);
    const center = new THREE.Vector3(0, 9, 0);
    const size = new THREE.Vector3(8, 16, 8);
    if (!box.isEmpty()) {
      box.getCenter(center);
      box.getSize(size);
    }
    const maxDim = Math.max(size.x, size.y, size.z, 2);
    modelBoundsRef.current = { center: center.clone(), maxDim };

    const camera = new THREE.PerspectiveCamera(40, width / height, 0.05, maxDim * 35);
    const frontPos = computePresetPosition('front', center, maxDim);
    camera.position.copy(frontPos);
    cameraRef.current = camera;

    const controls = new OrbitControls(camera, renderer.domElement);
    controls.target.copy(center);
    controls.enableDamping = true;
    controls.dampingFactor = 0.08;
    controls.update();
    controlsRef.current = controls;

    const handleControlChange = () => {
      if (applyingExternalRef.current || !onCameraChange) return;
      onCameraChange({
        position: [camera.position.x, camera.position.y, camera.position.z],
        target: [controls.target.x, controls.target.y, controls.target.z],
      });
    };
    controls.addEventListener('change', handleControlChange);

    let rafId = 0;
    const animate = () => {
      rafId = window.requestAnimationFrame(animate);
      controls.update();
      renderer.render(scene, camera);
    };
    animate();

    const handleResize = () => {
      if (!container) return;
      const w = Math.max(Math.floor(container.clientWidth), 200);
      const h = Math.max(Math.floor(container.clientHeight), 200);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setSize(w, h, false);
    };
    window.addEventListener('resize', handleResize);
    let resizeObserver: ResizeObserver | null = null;
    if (typeof ResizeObserver !== 'undefined') {
      resizeObserver = new ResizeObserver(() => handleResize());
      resizeObserver.observe(container);
    }

    return () => {
      window.cancelAnimationFrame(rafId);
      window.removeEventListener('resize', handleResize);
      if (resizeObserver) resizeObserver.disconnect();
      controls.removeEventListener('change', handleControlChange);
      controls.dispose();
      disposeObject3D(contentRoot);
      dummyTexture.dispose();
      grid.dispose();
      renderer.dispose();
      cameraRef.current = null;
      controlsRef.current = null;
    };
  }, [
    mesh,
    overlayMesh,
    vertexDiff,
    wireframe,
    showBones,
    showRigidBodies,
    showHeatmap,
    shadingMode,
    showOutline,
    hiddenMaterials,
  ]);

  // Apply quick camera preset views (正面 / 背面 / 左侧 / 右侧 / 重置)
  useEffect(() => {
    if (!cameraPreset || !cameraRef.current || !controlsRef.current) return;
    const { center, maxDim } = modelBoundsRef.current;
    const nextPos = computePresetPosition(cameraPreset.view, center, maxDim);
    cameraRef.current.position.copy(nextPos);
    controlsRef.current.target.copy(center);
    controlsRef.current.update();
    if (onCameraChange) {
      onCameraChange({
        position: [nextPos.x, nextPos.y, nextPos.z],
        target: [center.x, center.y, center.z],
      });
    }
  }, [cameraPreset?.seq, cameraPreset?.view]);

  // Apply synchronized camera updates from sibling viewport
  useEffect(() => {
    if (!externalCamera || !cameraRef.current || !controlsRef.current) return;
    applyingExternalRef.current = true;
    cameraRef.current.position.set(...externalCamera.position);
    controlsRef.current.target.set(...externalCamera.target);
    controlsRef.current.update();
    applyingExternalRef.current = false;
  }, [externalCamera]);

  return (
    <div className="relative flex-1 min-w-0 min-h-[320px] h-full rounded-xl bg-[#0D1016] border border-[#242B39] overflow-hidden flex flex-col">
      {label && (
        <div className="absolute top-2.5 left-2.5 z-10 px-2.5 py-1 rounded-lg bg-[#0D1016]/85 backdrop-blur-sm border border-white/10 text-[11px] font-mono-num text-[#DCE2EE]">
          {label}
        </div>
      )}

      {webglError ? (
        <div
          data-testid="webgl-fallback-view"
          className="flex-1 flex flex-col items-center justify-center p-6 text-center space-y-2 text-[#9BA5B8]"
        >
          <div className="text-[13px] font-semibold text-[#E8EDF7]">
            3D 几何载荷已就绪（无 WebGL 环境降级展示）
          </div>
          <div className="text-[11.5px] font-mono-num text-[#8792A7]">
            {mesh.fileName} · {mesh.vertexCount} 顶点 · {mesh.faceCount} 面 ·{' '}
            {mesh.submeshes.length} 材质组 · {mesh.bones.length} 骨骼 ·{' '}
            {mesh.rigidBodies.length} 刚体
          </div>
          <div className="text-[11px] text-[#6F798D]">{webglError}</div>
        </div>
      ) : (
        <div ref={containerRef} className="flex-1 w-full h-full min-h-0" />
      )}
    </div>
  );
}
