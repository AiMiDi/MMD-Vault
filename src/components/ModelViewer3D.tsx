import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import type { Preview3dMeshPayload, Preview3dVertexDiff } from '../types/models';

export interface CameraSyncPose {
  position: [number, number, number];
  target: [number, number, number];
}

interface ModelViewer3DProps {
  mesh: Preview3dMeshPayload;
  overlayMesh?: Preview3dMeshPayload | null;
  vertexDiff?: Preview3dVertexDiff | null;
  wireframe: boolean;
  showBones: boolean;
  showRigidBodies: boolean;
  showHeatmap: boolean;
  hiddenMaterials: Record<string, boolean>;
  externalCamera?: CameraSyncPose | null;
  onCameraChange?: (pose: CameraSyncPose) => void;
  label?: string;
}

function buildGroupFromPayload(
  payload: Preview3dMeshPayload,
  opts: {
    wireframe: boolean;
    showHeatmap: boolean;
    vertexDiff?: Preview3dVertexDiff | null;
    hiddenMaterials: Record<string, boolean>;
    isGhostOverlay?: boolean;
  },
): THREE.Group {
  const group = new THREE.Group();
  let runningVertexOffset = 0;

  for (const sub of payload.submeshes) {
    const vertCount = Math.floor(sub.positions.length / 3);
    if (opts.hiddenMaterials[sub.materialName] || vertCount === 0) {
      runningVertexOffset += vertCount;
      continue;
    }

    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute(
      'position',
      new THREE.Float32BufferAttribute(sub.positions, 3),
    );
    if (sub.normals && sub.normals.length === sub.positions.length) {
      geometry.setAttribute(
        'normal',
        new THREE.Float32BufferAttribute(sub.normals, 3),
      );
    } else {
      geometry.computeVertexNormals();
    }
    if (sub.uvs && sub.uvs.length === vertCount * 2) {
      geometry.setAttribute('uv', new THREE.Float32BufferAttribute(sub.uvs, 2));
    }
    if (sub.indices && sub.indices.length > 0) {
      geometry.setIndex(sub.indices);
    }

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

    const [r, g, b, a] = sub.diffuse ?? [0.75, 0.8, 0.88, 1];
    const material = opts.isGhostOverlay
      ? new THREE.MeshStandardMaterial({
          color: new THREE.Color('#38BDF8'),
          transparent: true,
          opacity: 0.32,
          wireframe: true,
          depthWrite: false,
        })
      : new THREE.MeshStandardMaterial({
          color: useHeatmap ? new THREE.Color('#FFFFFF') : new THREE.Color(r, g, b),
          vertexColors: useHeatmap,
          roughness: 0.52,
          metalness: 0.12,
          wireframe: opts.wireframe,
          transparent: a < 0.99,
          opacity: Math.max(0.15, a),
          side: THREE.DoubleSide,
        });

    const meshObj = new THREE.Mesh(geometry, material);
    meshObj.name = sub.materialName;
    group.add(meshObj);
    runningVertexOffset += vertCount;
  }

  return group;
}

function buildSkeletonGroup(payload: Preview3dMeshPayload): THREE.Group {
  const group = new THREE.Group();
  if (payload.bones.length === 0) return group;

  const pts: number[] = [];
  for (const bone of payload.bones) {
    pts.push(
      bone.parentPos[0],
      bone.parentPos[1],
      bone.parentPos[2],
      bone.pos[0],
      bone.pos[1],
      bone.pos[2],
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
    m.position.set(rb.position[0], rb.position[1], rb.position[2]);
    m.rotation.set(rb.rotation[0], rb.rotation[1], rb.rotation[2]);
    m.renderOrder = 11;
    group.add(m);
  }
  return group;
}

function disposeObject3D(root: THREE.Object3D) {
  root.traverse((obj) => {
    const mesh = obj as THREE.Mesh;
    if (mesh.geometry) mesh.geometry.dispose();
    if (Array.isArray(mesh.material)) {
      mesh.material.forEach((m) => m.dispose());
    } else if (mesh.material) {
      mesh.material.dispose();
    }
  });
}

export default function ModelViewer3D({
  mesh,
  overlayMesh,
  vertexDiff,
  wireframe,
  showBones,
  showRigidBodies,
  showHeatmap,
  hiddenMaterials,
  externalCamera,
  onCameraChange,
  label,
}: ModelViewer3DProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const cameraRef = useRef<THREE.PerspectiveCamera | null>(null);
  const controlsRef = useRef<OrbitControls | null>(null);
  const applyingExternalRef = useRef(false);
  const [webglError, setWebglError] = useState<string | null>(null);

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
    renderer.setSize(width, height);
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.setClearColor(0x0d1016, 1);

    container.innerHTML = '';
    container.appendChild(renderer.domElement);

    const scene = new THREE.Scene();
    scene.add(new THREE.AmbientLight(0xdbeafe, 0.72));

    const keyLight = new THREE.DirectionalLight(0xffffff, 1.15);
    keyLight.position.set(14, 22, 18);
    scene.add(keyLight);

    const rimLight = new THREE.DirectionalLight(0x60a5fa, 0.6);
    rimLight.position.set(-16, 12, -14);
    scene.add(rimLight);

    const grid = new THREE.GridHelper(32, 32, 0x2c364a, 0x1a202c);
    scene.add(grid);

    const contentRoot = new THREE.Group();
    const primaryGroup = buildGroupFromPayload(mesh, {
      wireframe,
      showHeatmap,
      vertexDiff,
      hiddenMaterials,
    });
    contentRoot.add(primaryGroup);

    if (overlayMesh) {
      const ghostGroup = buildGroupFromPayload(overlayMesh, {
        wireframe: true,
        showHeatmap: false,
        hiddenMaterials,
        isGhostOverlay: true,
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

    // Frame camera automatically around model bounding box
    const box = new THREE.Box3().setFromObject(primaryGroup);
    const center = new THREE.Vector3(0, 9, 0);
    const size = new THREE.Vector3(8, 16, 8);
    if (!box.isEmpty()) {
      box.getCenter(center);
      box.getSize(size);
    }
    const maxDim = Math.max(size.x, size.y, size.z, 2);

    const camera = new THREE.PerspectiveCamera(42, width / height, 0.05, maxDim * 30);
    camera.position.set(center.x + maxDim * 0.45, center.y + maxDim * 0.12, center.z + maxDim * 1.6);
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
      const w = Math.max(container.clientWidth, 240);
      const h = Math.max(container.clientHeight, 220);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setSize(w, h);
    };
    window.addEventListener('resize', handleResize);

    return () => {
      window.cancelAnimationFrame(rafId);
      window.removeEventListener('resize', handleResize);
      controls.removeEventListener('change', handleControlChange);
      controls.dispose();
      disposeObject3D(contentRoot);
      grid.dispose();
      renderer.dispose();
      cameraRef.current = null;
      controlsRef.current = null;
    };
  }, [mesh, overlayMesh, vertexDiff, wireframe, showBones, showRigidBodies, showHeatmap, hiddenMaterials]);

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
    <div className="relative flex-1 min-h-[360px] rounded-xl bg-[#0D1016] border border-[#242B39] overflow-hidden flex flex-col">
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
        <div ref={containerRef} className="flex-1 w-full h-full min-h-[360px]" />
      )}
    </div>
  );
}
