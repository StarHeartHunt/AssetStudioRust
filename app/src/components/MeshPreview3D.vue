<script setup lang="ts">
import { ref, watch, onMounted, onBeforeUnmount } from 'vue';
import * as THREE from 'three';
import type { MeshPreviewData } from '~/types/assetstudio';

const props = defineProps<{
  mesh: MeshPreviewData;
}>();

const { state } = useAssetStudio();

const containerEl = ref<HTMLElement | null>(null);

let renderer: THREE.WebGLRenderer | null = null;
let scene: THREE.Scene | null = null;
let camera: THREE.PerspectiveCamera | null = null;
let meshGroup: THREE.Group | null = null;
let solidMesh: THREE.Mesh | null = null;
let wireMesh: THREE.Mesh | null = null;
let solidMaterial: THREE.MeshPhongMaterial | null = null;
let wireMaterial: THREE.MeshBasicMaterial | null = null;
let resizeObserver: ResizeObserver | null = null;
let animId = 0;

// Spherical orbit camera state matching AssetStudio glControl1 controls
const target = new THREE.Vector3();
let radius = 3;
let theta = Math.PI * 0.25;
let phi = Math.PI * 0.35;
let baseRadius = 3;
const baseTarget = new THREE.Vector3();

let dragMode: 'none' | 'rotate' | 'pan' = 'none';
let lastX = 0;
let lastY = 0;

function updateCamera() {
  if (!camera) return;
  const sinPhi = Math.sin(phi);
  camera.position.set(
    target.x + radius * sinPhi * Math.cos(theta),
    target.y + radius * Math.cos(phi),
    target.z + radius * sinPhi * Math.sin(theta)
  );
  camera.lookAt(target);
}

function resetCamera() {
  target.copy(baseTarget);
  radius = baseRadius;
  theta = Math.PI * 0.25;
  phi = Math.PI * 0.38;
  updateCamera();
}

function buildGeometry(data: MeshPreviewData): THREE.BufferGeometry {
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(data.positions, 3));

  const useSmooth = state.meshNormalMode === 1 || !data.has_mesh_normals;
  const normals = useSmooth && data.smooth_normals.length === data.positions.length
    ? data.smooth_normals
    : data.normals;
  if (normals.length === data.positions.length) {
    geo.setAttribute('normal', new THREE.Float32BufferAttribute(normals, 3));
  } else {
    geo.computeVertexNormals();
  }

  if (data.colors.length === (data.positions.length / 3) * 4) {
    // Strip alpha into RGB vertex color buffer for Three.js MeshPhongMaterial
    const vertCount = data.positions.length / 3;
    const rgb = new Float32Array(vertCount * 3);
    for (let i = 0; i < vertCount; i++) {
      rgb[i * 3] = data.colors[i * 4] ?? 1;
      rgb[i * 3 + 1] = data.colors[i * 4 + 1] ?? 1;
      rgb[i * 3 + 2] = data.colors[i * 4 + 2] ?? 1;
    }
    geo.setAttribute('color', new THREE.BufferAttribute(rgb, 3));
  }

  if (data.uvs.length === (data.positions.length / 3) * 2) {
    geo.setAttribute('uv', new THREE.Float32BufferAttribute(data.uvs, 2));
  }

  if (data.indices.length > 0) {
    geo.setIndex(data.indices);
  }
  return geo;
}

function disposeMesh() {
  if (meshGroup && scene) {
    scene.remove(meshGroup);
  }
  if (solidMesh) {
    solidMesh.geometry.dispose();
    solidMesh = null;
  }
  if (wireMesh) {
    wireMesh.geometry.dispose();
    wireMesh = null;
  }
  if (solidMaterial) {
    solidMaterial.dispose();
    solidMaterial = null;
  }
  if (wireMaterial) {
    wireMaterial.dispose();
    wireMaterial = null;
  }
  meshGroup = null;
}

function applyDisplayModes() {
  if (!solidMesh || !wireMesh || !solidMaterial) return;
  const wf = state.meshWireframeMode;
  solidMesh.visible = wf === 0 || wf === 2;
  wireMesh.visible = wf === 1 || wf === 2;

  const useColors = state.meshShadeMode === 1 && props.mesh.has_vertex_colors;
  solidMaterial.vertexColors = useColors;
  solidMaterial.color.setHex(useColors ? 0xffffff : 0xd8dee9);
  solidMaterial.needsUpdate = true;
}

function rebuildMesh(refitCamera: boolean) {
  if (!scene) return;
  disposeMesh();

  const data = props.mesh;
  const geo = buildGeometry(data);

  solidMaterial = new THREE.MeshPhongMaterial({
    color: 0xd8dee9,
    specular: 0x333333,
    shininess: 28,
    side: THREE.DoubleSide,
    polygonOffset: true,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 1,
  });

  wireMaterial = new THREE.MeshBasicMaterial({
    color: 0x111827,
    wireframe: true,
    transparent: true,
    opacity: 0.72,
  });

  solidMesh = new THREE.Mesh(geo, solidMaterial);
  wireMesh = new THREE.Mesh(geo.clone(), wireMaterial);

  meshGroup = new THREE.Group();
  meshGroup.add(solidMesh);
  meshGroup.add(wireMesh);
  scene.add(meshGroup);

  applyDisplayModes();

  if (refitCamera) {
    const min = new THREE.Vector3(...data.bbox_min);
    const max = new THREE.Vector3(...data.bbox_max);
    const size = new THREE.Vector3().subVectors(max, min);
    baseTarget.addVectors(min, max).multiplyScalar(0.5);
    const diag = Math.max(size.length(), 0.01);
    baseRadius = diag * 1.45;
    if (camera) {
      camera.near = Math.max(diag * 0.001, 0.001);
      camera.far = Math.max(diag * 100, 1000);
      camera.updateProjectionMatrix();
    }
    resetCamera();
  }
}

function onPointerDown(e: PointerEvent) {
  e.preventDefault();
  if (e.button === 0) dragMode = 'rotate';
  else if (e.button === 2 || e.button === 1) dragMode = 'pan';
  lastX = e.clientX;
  lastY = e.clientY;
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
}

function onPointerMove(e: PointerEvent) {
  if (dragMode === 'none' || !camera) return;
  const dx = e.clientX - lastX;
  const dy = e.clientY - lastY;
  lastX = e.clientX;
  lastY = e.clientY;

  if (dragMode === 'rotate') {
    theta -= dx * 0.008;
    phi = Math.max(0.05, Math.min(Math.PI - 0.05, phi - dy * 0.008));
    updateCamera();
  } else if (dragMode === 'pan') {
    const panScale = radius * 0.0015;
    const right = new THREE.Vector3().setFromMatrixColumn(camera.matrix, 0);
    const up = new THREE.Vector3().setFromMatrixColumn(camera.matrix, 1);
    target.addScaledVector(right, -dx * panScale);
    target.addScaledVector(up, dy * panScale);
    updateCamera();
  }
}

function onPointerUp(e: PointerEvent) {
  dragMode = 'none';
  try {
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
  } catch {
    // ignore
  }
}

function onWheel(e: WheelEvent) {
  e.preventDefault();
  const factor = e.deltaY > 0 ? 1.12 : 0.89;
  radius = Math.max(baseRadius * 0.05, Math.min(baseRadius * 20, radius * factor));
  updateCamera();
}

function cycleWireframe() {
  state.meshWireframeMode = ((state.meshWireframeMode + 1) % 3) as 0 | 1 | 2;
}
function toggleShade() {
  state.meshShadeMode = (state.meshShadeMode === 0 ? 1 : 0) as 0 | 1;
}
function toggleNormals() {
  state.meshNormalMode = (state.meshNormalMode === 0 ? 1 : 0) as 0 | 1;
}

const wireframeLabels = ['Fill', 'Wireframe', 'Fill + Wire'];

onMounted(() => {
  const el = containerEl.value;
  if (!el) return;

  scene = new THREE.Scene();
  // Classic AssetStudio OpenGL CadetBlue background (#5F9EA0)
  scene.background = new THREE.Color(0x5f9ea0);

  camera = new THREE.PerspectiveCamera(45, Math.max(1, el.clientWidth) / Math.max(1, el.clientHeight), 0.01, 2000);

  const hemi = new THREE.HemisphereLight(0xffffff, 0x3b4d54, 0.75);
  scene.add(hemi);

  const keyLight = new THREE.DirectionalLight(0xffffff, 0.9);
  keyLight.position.set(1.5, 2.5, 2.0);
  camera.add(keyLight);

  const fillLight = new THREE.DirectionalLight(0xdbeafe, 0.35);
  fillLight.position.set(-2.0, -1.0, -1.5);
  camera.add(fillLight);

  scene.add(camera);

  renderer = new THREE.WebGLRenderer({ antialias: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  renderer.setSize(el.clientWidth || 640, el.clientHeight || 480);
  el.appendChild(renderer.domElement);

  rebuildMesh(true);

  resizeObserver = new ResizeObserver(() => {
    if (!el || !renderer || !camera) return;
    const w = Math.max(1, el.clientWidth);
    const h = Math.max(1, el.clientHeight);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    renderer.setSize(w, h);
  });
  resizeObserver.observe(el);

  const renderLoop = () => {
    animId = requestAnimationFrame(renderLoop);
    if (renderer && scene && camera) {
      renderer.render(scene, camera);
    }
  };
  renderLoop();
});

watch(
  () => props.mesh,
  () => rebuildMesh(true)
);

watch(
  () => [state.meshWireframeMode, state.meshShadeMode],
  () => applyDisplayModes()
);

watch(
  () => state.meshNormalMode,
  () => rebuildMesh(false)
);

onBeforeUnmount(() => {
  cancelAnimationFrame(animId);
  resizeObserver?.disconnect();
  disposeMesh();
  if (renderer) {
    renderer.dispose();
    renderer.domElement.remove();
    renderer = null;
  }
  scene = null;
  camera = null;
});
</script>

<template>
  <div style="position: relative; flex: 1; display: flex; flex-direction: column; min-height: 0">
    <!-- Top-right quick viewport controls matching glControl1 hotkeys -->
    <div
      style="
        position: absolute;
        top: 8px;
        right: 8px;
        z-index: 20;
        display: flex;
        gap: 4px;
        background: var(--overlay-bg);
        padding: 4px 6px;
        border-radius: 6px;
        backdrop-filter: blur(4px);
      "
    >
      <button class="as-btn" title="Ctrl+W: Cycle wireframe" @click="cycleWireframe">
        {{ wireframeLabels[state.meshWireframeMode] }}
      </button>
      <button
        class="as-btn"
        :class="{ active: state.meshShadeMode === 1 }"
        :disabled="!mesh.has_vertex_colors"
        title="Ctrl+S: Toggle vertex colors"
        @click="toggleShade"
      >
        {{ state.meshShadeMode === 1 && mesh.has_vertex_colors ? 'VertColor' : 'Shaded' }}
      </button>
      <button
        class="as-btn"
        :class="{ active: state.meshNormalMode === 1 }"
        title="Ctrl+N: Toggle mesh vs smooth normals"
        @click="toggleNormals"
      >
        {{ state.meshNormalMode === 1 ? 'Smooth N' : 'Mesh N' }}
      </button>
      <button class="as-btn" title="Reset camera" @click="resetCamera">Reset</button>
    </div>

    <div
      ref="containerEl"
      style="flex: 1; width: 100%; height: 100%; cursor: grab; overflow: hidden"
      @pointerdown="onPointerDown"
      @pointermove="onPointerMove"
      @pointerup="onPointerUp"
      @wheel="onWheel"
      @contextmenu.prevent
      @dblclick="resetCamera"
    />
  </div>
</template>
