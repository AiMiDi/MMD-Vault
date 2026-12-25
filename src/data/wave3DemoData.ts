import type {
  BuildAssemblyRequest,
  BuildAssemblyResponse,
  CategoriesListResponse,
  MediaTracksResponse,
  PartItem,
  Preview3dMeshPayload,
  Preview3dResponse,
  Preview3dSubmesh,
  ReferenceListResponse,
  ReferenceSetDto,
  ReferenceVersionDetailDto,
  ReferenceVersionListResponse,
  ResolveAssemblyRequest,
  ResolveAssemblyResponse,
  SavedAssemblySummary,
} from '../types/models';

export function buildDemoParts(): PartItem[] {
  return [
    {
      id: 'part-body-ac',
      occurrenceId: 'occ-body-ac',
      assetId: 'var-anch-body-hi',
      assetName: '00_安克雷奇_高模',
      characterName: '安克雷奇',
      commitId: 'ver-anch-body-2',
      versionLabel: 'v2.1',
      fileId: 'f-body-pmx',
      sourceFormat: 'pmx',
      name: 'AC_Body_Base',
      displayName: '安克雷奇高模素体',
      slot: 'body',
      groupKey: 'ac-body-core',
      level: 'L2',
      partAssetId: 'part-asset-body-ac',
      partCommitId: 'part-c-body-1',
      vertexCount: 39_409,
      faceCount: 65_617,
      materials: ['Skin_Body', 'Face_Main', 'Eye_Iris'],
      textures: ['tex/body_albedo.png', 'tex/face_tex.png'],
      bones: ['センター', '上半身', '下半身', '左腕', '右腕'],
      dependencies: ['tex/body_albedo.png', 'tex/face_tex.png'],
      confidence: 0.98,
      needsReview: false,
      excluded: false,
      reviewState: 'confirmed',
      compatibleChars: ['安克雷奇'],
      tags: ['素体', 'AC_Body_Rig', '标准骨架'],
      warnings: [],
    },
    {
      id: 'part-shirt-top',
      occurrenceId: 'occ-shirt-top',
      assetId: 'var-anch-pajama',
      assetName: '安克雷奇_睡衣版',
      characterName: '安克雷奇',
      commitId: 'ver-anch-pj-4',
      versionLabel: 'v1.4',
      fileId: 'f-shirt-blend',
      sourceFormat: 'blend',
      name: 'AC_T_01_偏肩长上衣',
      displayName: '偏肩长上衣（睡衣主件）',
      slot: 'top',
      groupKey: 'ac-sleep-top',
      level: 'L2',
      partAssetId: 'part-asset-shirt-top',
      partCommitId: 'part-c-shirt-2',
      vertexCount: 41_052,
      faceCount: 78_920,
      materials: ['Sleep_Silk', 'Lace_Trim'],
      textures: ['tex/0026_Sleep_Color.png', 'tex/0025_Lace_Color.png'],
      bones: ['上半身2', 'スカート_前L_04', 'スカート_前R_04'],
      dependencies: ['AC_Body_Rig', 'tex/0026_Sleep_Color.png', 'tex/0025_Lace_Color.png'],
      confidence: 0.95,
      needsReview: false,
      excluded: false,
      reviewState: 'confirmed',
      compatibleChars: ['安克雷奇'],
      tags: ['长上衣', '25形态键', '五圈下摆'],
      warnings: [],
    },
    {
      id: 'part-moon-hair',
      occurrenceId: 'occ-moon-hair',
      assetId: 'var-anch-moon',
      assetName: '舟畔共明月',
      characterName: '安克雷奇',
      commitId: 'ver-anch-moon-2',
      versionLabel: 'v1.2',
      fileId: 'f-moon-pmx',
      sourceFormat: 'pmx',
      name: 'Moon_Twin_Braids',
      displayName: '舟畔共明月 · 双辫披发',
      slot: 'hair',
      groupKey: 'ac-moon-hair',
      level: 'L2',
      partAssetId: 'part-asset-moon-hair',
      partCommitId: 'part-c-hair-1',
      vertexCount: 28_640,
      faceCount: 51_120,
      materials: ['Hair_Front', 'Hair_Braid_L', 'Hair_Braid_R'],
      textures: ['tex/hair_moon_diff.png', 'tex/hair_spec.spa'],
      bones: ['頭', '左辫_01', '右辫_01'],
      dependencies: ['tex/hair_moon_diff.png', 'tex/hair_spec.spa'],
      confidence: 0.92,
      needsReview: false,
      excluded: false,
      reviewState: 'confirmed',
      compatibleChars: ['安克雷奇'],
      tags: ['发型', '双辫', '物理发束'],
      warnings: ['合图材质 Hair_Front 共享部分刘海 UV 区域'],
    },
    {
      id: 'part-full-merged',
      occurrenceId: 'occ-full-merged',
      assetId: 'var-anch-orig-rel',
      assetName: '安克雷奇_正式版1',
      characterName: '安克雷奇',
      commitId: 'ver-anch-orig-3',
      versionLabel: 'v1.5',
      fileId: 'f-full-blend',
      sourceFormat: 'blend',
      name: 'AC_Full',
      displayName: '原服装完整版（25 材质合并网格）',
      slot: 'outfit',
      groupKey: null,
      level: 'L1',
      partAssetId: null,
      partCommitId: null,
      vertexCount: 48_384,
      faceCount: 76_393,
      materials: ['Mat_Dress_01', 'Mat_Ribbon', 'Mat_Collar', 'Mat_Metal'],
      textures: ['tex/orig_atlas_4k.png'],
      bones: ['AC_Full_Rig', '上半身', '下半身'],
      dependencies: ['AC_Full_Rig', 'tex/orig_atlas_4k.png'],
      confidence: 0.58,
      needsReview: true,
      excluded: false,
      reviewState: 'auto',
      compatibleChars: ['安克雷奇'],
      tags: ['合并网格', '待人工拆分'],
      warnings: ['合并网格包含 25 个材质槽与共用顶点，需人工核对后方可独立提取'],
    },
    {
      id: 'part-nakh-jacket',
      occurrenceId: 'occ-nakh-jacket',
      assetId: 'var-nakh-race',
      assetName: '纳西莫夫赛车服_精修',
      characterName: '纳西莫夫',
      commitId: 'ver-nakh-race-2',
      versionLabel: 'v1.3',
      fileId: 'f-nakh-pmx',
      sourceFormat: 'pmx',
      name: 'Nakh_Race_Jacket',
      displayName: '纳西莫夫漆皮赛车外套',
      slot: 'top',
      groupKey: 'nakh-race-top',
      level: 'L2',
      partAssetId: 'part-asset-nakh-jacket',
      partCommitId: 'part-c-nakh-1',
      vertexCount: 31_220,
      faceCount: 58_410,
      materials: ['Latex_Jacket', 'Zipper_Metal'],
      textures: ['tex/suit_gloss.png'],
      bones: ['上半身', '左肩', '右肩', '拉链_01'],
      dependencies: ['tex/suit_gloss.png'],
      confidence: 0.91,
      needsReview: false,
      excluded: false,
      reviewState: 'confirmed',
      compatibleChars: ['纳西莫夫'],
      tags: ['赛车服', '跨角色需适配'],
      warnings: [],
    },
    {
      id: 'part-moon-shoes',
      occurrenceId: 'occ-moon-shoes',
      assetId: 'var-anch-moon',
      assetName: '舟畔共明月',
      characterName: '安克雷奇',
      commitId: 'ver-anch-moon-2',
      versionLabel: 'v1.2',
      fileId: 'f-moon-pmx',
      sourceFormat: 'pmx',
      name: 'Moon_Silk_Shoes',
      displayName: '舟畔绣花鞋',
      slot: 'shoes',
      groupKey: 'ac-moon-shoes',
      level: 'L2',
      partAssetId: 'part-asset-moon-shoes',
      partCommitId: 'part-c-shoes-1',
      vertexCount: 8_420,
      faceCount: 15_120,
      materials: ['Shoe_Silk', 'Shoe_Sole'],
      textures: ['tex/shoes_embroidery.png'],
      bones: ['左足首', '右足首'],
      dependencies: ['tex/shoes_embroidery.png'],
      confidence: 0.94,
      needsReview: false,
      excluded: false,
      reviewState: 'confirmed',
      compatibleChars: ['安克雷奇'],
      tags: ['鞋', '高跟基准'],
      warnings: [],
    },
  ];
}

export function buildDemoMediaTracks(): MediaTracksResponse {
  const peaks = Array.from({ length: 128 }, (_, i) => {
    const t = i / 128;
    const wave =
      0.35 +
      0.32 * Math.abs(Math.sin(t * Math.PI * 10)) +
      0.24 * Math.abs(Math.cos(t * Math.PI * 23));
    return Number(Math.min(1, Math.max(0.08, wave)).toFixed(3));
  });

  return {
    assetId: 'media-stage-demo',
    assetName: '双角色共舞 · 步态与配乐工程',
    commitId: 'media-c-2',
    versionLabel: 'v1.1',
    tracks: [
      {
        id: 'trk-dancer-a',
        trackKind: 'motion',
        trackName: '安克雷奇主舞动作 (StepTest.vmd)',
        targetAssetId: 'var-anch-pajama',
        targetCommitId: 'ver-anch-pj-4',
        fileId: 'f-vmd-a',
        relPath: 'motion/StepTest.vmd',
        blake3Hash: '711c04a149d5aa01',
        offsetUs: 0,
        fpsNum: 30,
        fpsDen: 1,
        inUs: 0,
        outUs: 8_000_000,
        speed: 1,
        loopFlag: false,
        frameMax: 240,
        keyframeCount: 497,
        isCameraOnly: false,
        isPose: false,
      },
      {
        id: 'trk-dancer-b',
        trackKind: 'motion',
        trackName: '纳西莫夫伴舞动作 (Hair_Test.vmd)',
        targetAssetId: 'var-nakh-race',
        targetCommitId: 'ver-nakh-race-2',
        fileId: 'f-vmd-b',
        relPath: 'motion/Hair_Test.vmd',
        blake3Hash: 'aa990122bc33ef11',
        offsetUs: 33_333,
        fpsNum: 30,
        fpsDen: 1,
        inUs: 0,
        outUs: 10_000_000,
        speed: 1,
        loopFlag: false,
        frameMax: 300,
        keyframeCount: 900,
        isCameraOnly: false,
        isPose: false,
      },
      {
        id: 'trk-cam',
        trackKind: 'camera',
        trackName: '镜头轨 (Toon_Camera.vmd)',
        fileId: 'f-vmd-cam',
        relPath: 'camera/Toon_Camera.vmd',
        blake3Hash: 'cc33445511229900',
        offsetUs: 0,
        fpsNum: 30,
        fpsDen: 1,
        speed: 1,
        loopFlag: false,
        frameMax: 240,
        keyframeCount: 15,
        isCameraOnly: true,
        isPose: false,
      },
      {
        id: 'trk-audio',
        trackKind: 'audio',
        trackName: '主配乐原曲 (bgm_master.wav)',
        fileId: 'f-wav-1',
        relPath: 'audio/bgm_master.wav',
        blake3Hash: '88aa77bb66cc55dd',
        offsetUs: 0,
        fpsNum: 30,
        fpsDen: 1,
        speed: 1,
        loopFlag: false,
      },
    ],
    audioInfos: [
      {
        fileId: 'f-wav-1',
        commitId: 'media-c-2',
        fileName: 'audio/bgm_master.wav',
        blake3Hash: '88aa77bb66cc55dd1122334455667788',
        formatTag: 'PCM',
        sampleRate: 48_000,
        bitsPerSample: 16,
        channels: 2,
        sampleCount: 384_000,
        durationUs: 8_000_000,
        waveformPeaks: peaks,
        riffChunks: ['fmt ', 'LIST', 'data'],
        warnings: [],
      },
      {
        fileId: 'f-wav-2',
        commitId: 'media-c-2',
        fileName: 'alt/bgm_master.wav',
        blake3Hash: 'ff00ee11dd22cc339988776655443322',
        formatTag: 'PCM',
        sampleRate: 44_100,
        bitsPerSample: 16,
        channels: 2,
        sampleCount: 441_000,
        durationUs: 10_000_000,
        waveformPeaks: peaks.map((p) => Number((p * 0.78).toFixed(3))),
        riffChunks: ['fmt ', 'data'],
        warnings: ['存在同名但内容哈希不同的 WAV 文件，请按 BLAKE3 核对配对'],
      },
    ],
    pairings: [
      {
        vmdFileId: 'f-vmd-a',
        vmdRelPath: 'motion/StepTest.vmd',
        wavFileId: 'f-wav-1',
        wavRelPath: 'audio/bgm_master.wav',
        wavBlake3Hash: '88aa77bb66cc55dd1122334455667788',
        confidence: 0.96,
        durationDiffMs: 0,
        reasons: ['同项目目录关联', '30fps 时长 (8.00s) 与音频精准匹配'],
        sameNameConflict: false,
      },
      {
        vmdFileId: 'f-vmd-a',
        vmdRelPath: 'motion/StepTest.vmd',
        wavFileId: 'f-wav-2',
        wavRelPath: 'alt/bgm_master.wav',
        wavBlake3Hash: 'ff00ee11dd22cc339988776655443322',
        confidence: 0.48,
        durationDiffMs: 2000,
        reasons: ['同名候选，但 BLAKE3 内容哈希不同且时长相差 2.0s'],
        sameNameConflict: true,
      },
    ],
  };
}

function makeBoxSubmesh(
  materialIndex: number,
  materialName: string,
  diffuse: [number, number, number, number],
  cx: number,
  cy: number,
  cz: number,
  sx: number,
  sy: number,
  sz: number,
): Preview3dSubmesh {
  const hx = sx / 2;
  const hy = sy / 2;
  const hz = sz / 2;
  const faces: Array<{ n: [number, number, number]; v: Array<[number, number, number]> }> = [
    { n: [0, 0, 1], v: [[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]] },
    { n: [0, 0, -1], v: [[hx, -hy, -hz], [-hx, -hy, -hz], [-hx, hy, -hz], [hx, hy, -hz]] },
    { n: [0, 1, 0], v: [[-hx, hy, hz], [hx, hy, hz], [hx, hy, -hz], [-hx, hy, -hz]] },
    { n: [0, -1, 0], v: [[-hx, -hy, -hz], [hx, -hy, -hz], [hx, -hy, hz], [-hx, -hy, hz]] },
    { n: [1, 0, 0], v: [[hx, -hy, hz], [hx, -hy, -hz], [hx, hy, -hz], [hx, hy, hz]] },
    { n: [-1, 0, 0], v: [[-hx, -hy, -hz], [-hx, -hy, hz], [-hx, hy, hz], [-hx, hy, -hz]] },
  ];
  const positions: number[] = [];
  const normals: number[] = [];
  const uvs: number[] = [];
  const indices: number[] = [];
  faces.forEach((f, fi) => {
    const base = fi * 4;
    f.v.forEach(([x, y, z], vi) => {
      positions.push(cx + x, cy + y, cz + z);
      normals.push(f.n[0], f.n[1], f.n[2]);
      uvs.push(vi === 1 || vi === 2 ? 1 : 0, vi >= 2 ? 1 : 0);
    });
    indices.push(base, base + 1, base + 2, base, base + 2, base + 3);
  });
  return { materialIndex, materialName, diffuse, positions, normals, uvs, indices };
}

function makeStylizedFigurePayload(
  commitId: string,
  versionLabel: string,
  fileName: string,
  skirtScale = 1.0,
): Preview3dMeshPayload {
  const submeshes: Preview3dSubmesh[] = [
    makeBoxSubmesh(0, 'Face_Head', [0.95, 0.85, 0.78, 1], 0, 15.2, 0, 2.2, 2.4, 2.2),
    makeBoxSubmesh(1, 'Hair_TwinBraid', [0.82, 0.88, 0.98, 1], 0, 15.5, -0.4, 3.2, 3.1, 2.4),
    makeBoxSubmesh(2, 'Sleep_Top_Silk', [0.46, 0.67, 0.96, 1], 0, 11.4, 0, 3.4, 4.4, 2.0),
    makeBoxSubmesh(
      3,
      'Skirt_FiveRing',
      [0.92, 0.78, 0.45, 1],
      0,
      7.4,
      0,
      4.4 * skirtScale,
      3.6,
      3.4 * skirtScale,
    ),
    makeBoxSubmesh(4, 'Body_Legs', [0.93, 0.83, 0.76, 1], 0, 3.2, 0, 2.2, 5.8, 1.5),
  ];

  const vertexCount = submeshes.reduce((s, m) => s + m.positions.length / 3, 0);
  const faceCount = submeshes.reduce((s, m) => s + m.indices.length / 3, 0);

  return {
    commitId,
    versionLabel,
    fileId: `demo-pmx-${commitId}`,
    fileName,
    format: 'pmx',
    vertexCount,
    faceCount,
    submeshes,
    bones: [
      { name: 'センター', parentPos: [0, 0, 0], pos: [0, 8.5, 0] },
      { name: '上半身', parentPos: [0, 8.5, 0], pos: [0, 12.2, 0] },
      { name: '頭', parentPos: [0, 12.2, 0], pos: [0, 15.2, 0] },
      { name: '左腕', parentPos: [0, 12.2, 0], pos: [-2.6, 11.4, 0] },
      { name: '右腕', parentPos: [0, 12.2, 0], pos: [2.6, 11.4, 0] },
      { name: '左足', parentPos: [0, 8.5, 0], pos: [-0.9, 1.0, 0] },
      { name: '右足', parentPos: [0, 8.5, 0], pos: [0.9, 1.0, 0] },
    ],
    rigidBodies: [
      { name: '胸碰撞体', shape: 'capsule', size: [1.1, 2.2, 1.1], position: [0, 11.4, 0], rotation: [0, 0, 0], physicsMode: 0 },
      { name: '裙摆_前L', shape: 'sphere', size: [0.85, 0.85, 0.85], position: [-1.4, 7.2, 1.2], rotation: [0, 0, 0], physicsMode: 1 },
      { name: '裙摆_前R', shape: 'sphere', size: [0.85, 0.85, 0.85], position: [1.4, 7.2, 1.2], rotation: [0, 0, 0], physicsMode: 1 },
      { name: '发束_L', shape: 'box', size: [0.6, 2.4, 0.6], position: [-1.7, 13.6, -0.7], rotation: [0, 0, 0], physicsMode: 1 },
    ],
  };
}

export function buildDemoPreview3d(
  commitId: string,
  compareCommitId?: string,
): Preview3dResponse {
  const primary = makeStylizedFigurePayload(commitId, 'v1.4', 'AC_Sleep_v1.pmx', 1.06);
  const compare = compareCommitId
    ? makeStylizedFigurePayload(compareCommitId, 'v1.2', 'AC_Sleep_v1.pmx', 0.94)
    : null;
  const vertexMask = compare
    ? Array.from({ length: primary.vertexCount }, (_, idx) => {
        if (idx >= 72 && idx < 96) return 2; // skirt position changed
        if (idx >= 48 && idx < 72) return 1; // top weight changed
        return 0;
      })
    : undefined;

  return {
    primary,
    compare,
    vertexDiff: compare
      ? {
          topologyMatched: true,
          coveragePct: 100,
          reason: null,
          changedVertexCount: 48,
          weightChangedCount: 24,
          positionChangedCount: 24,
          vertexMask,
        }
      : null,
    disclaimer:
      '预览器用于网格、材质分区、骨架与刚体结构检视；未复现 MMD 专属 Toon/SPA 渲染管线、Blender 驱动器与实时物理求解。',
  };
}

export function buildDemoResolveAssembly(
  req: ResolveAssemblyRequest,
): ResolveAssemblyResponse {
  const hasBody = req.slots.some((s) => s.slot === 'body');
  const hasCrossChar = req.slots.some(
    (s) => s.characterName && s.characterName !== '安克雷奇',
  );
  const hasL1Merged = req.slots.some((s) => s.level === 'L1');
  const issues: ResolveAssemblyResponse['compatibility']['issues'] = [];

  if (!hasBody) {
    issues.push({
      severity: 'error',
      code: 'MISSING_BODY_SLOT',
      slot: 'body',
      message: '缺少必需的「素体 (body)」槽位，无法生成独立可运行装配模型',
      fixHint: '请在左侧选择「素体」槽位并绑定已验证的高模素体部件',
    });
  }
  if (hasL1Merged) {
    issues.push({
      severity: 'error',
      code: 'UNEXTRACTED_L1_PART',
      slot: 'outfit',
      message: '所选部件仍为 L1 未拆分的合并网格，禁止直接自动装配为 L3',
      fixHint: '请先在「部件衣柜」核对材质并提取为独立 L2 部件，或仅下载 L2 原件包',
    });
  }
  if (hasCrossChar) {
    issues.push({
      severity: 'warning',
      code: 'CROSS_CHARACTER_ADAPTATION',
      slot: 'top',
      message: '检测到跨角色服装部件（纳西莫夫 → 安克雷奇），骨架比例与肩宽需要适配校正',
      fixHint: '可先下载原件包或创建「跨角色派生适配版本 (M9)」',
    });
  }

  const rig = !hasBody
    ? 'incompatible'
    : hasCrossChar
      ? 'needs_adaptation'
      : 'compatible';
  const geometry = hasL1Merged ? 'incompatible' : hasCrossChar ? 'needs_adaptation' : 'compatible';
  const overall =
    rig === 'incompatible' || geometry === 'incompatible'
      ? 'incompatible'
      : rig === 'needs_adaptation' || geometry === 'needs_adaptation'
        ? 'needs_adaptation'
        : 'compatible';

  return {
    name: req.name || '未命名换装搭配',
    slots: req.slots,
    dependencies: req.slots.map((s, idx) => ({
      assetId: s.assetId,
      assetName: s.assetName ?? s.assetId,
      commitId: s.commitId,
      versionLabel: s.versionLabel ?? 'v1.0',
      role: s.slot,
      requiredBy: s.slot,
      rawSize: 28_000_000 + idx * 14_500_000,
    })),
    totalBytes: req.slots.reduce((sum, _, idx) => sum + 28_000_000 + idx * 14_500_000, 0),
    compatibility: {
      overall,
      rig,
      textures: 'compatible',
      geometry,
      motion: 'unverified',
      issues,
    },
    allowedOutputs:
      overall === 'incompatible' ? ['sources'] : ['sources', 'pmx', 'blend'],
    manifestHash: 'd8a2f4c19e07b31a',
  };
}

export function buildDemoAssemblyBuild(req: BuildAssemblyRequest): BuildAssemblyResponse {
  return {
    jobId: `demo-job-${Date.now()}`,
    status: 'succeeded',
    targetFormat: req.targetFormat,
    downloadUrl: '#demo-assembly-download',
    outputAssetId: req.saveAsAssetName ? `asset-assembled-${Date.now()}` : null,
    outputCommitId: req.saveAsAssetName ? `commit-assembled-${Date.now()}` : null,
    verificationReport: {
      ok: true,
      engine: req.targetFormat === 'pmx' ? 'scanner-pmx + libmmd-cpp' : 'blender-5.3',
      vertexCount: 109_101,
      boneCount: 427,
      materialCount: 28,
      missingTextures: [],
      warnings: [],
      errors: [],
      physicsVerified: false,
    },
  };
}

export function buildDemoCategories(): CategoriesListResponse {
  return {
    categories: [
      {
        id: 'cat-wip',
        parentId: null,
        name: '重点精修',
        kind: 'custom',
        color: '#f59e0b',
        icon: 'folder',
        sortOrder: 0,
        assetCount: 2,
      },
      {
        id: 'cat-physics',
        parentId: 'cat-wip',
        name: '物理调校待测',
        kind: 'custom',
        color: '#38bdf8',
        icon: 'folder',
        sortOrder: 1,
        assetCount: 1,
      },
      {
        id: 'cat-release',
        parentId: null,
        name: '可发布成品',
        kind: 'custom',
        color: '#34d399',
        icon: 'folder',
        sortOrder: 2,
        assetCount: 2,
      },
      {
        id: 'cat-azur',
        parentId: null,
        name: '碧蓝航线 · 港区',
        kind: 'character',
        color: '#a78bfa',
        icon: 'folder',
        sortOrder: 3,
        assetCount: 3,
      },
    ],
    assetCategories: {
      'var-anch-pajama': ['cat-wip', 'cat-physics', 'cat-release', 'cat-azur'],
      'var-anch-body-hi': ['cat-release', 'cat-azur'],
      'var-anch-orig-rel': ['cat-release', 'cat-azur'],
      'var-anch-moon': ['cat-wip', 'cat-physics', 'cat-azur'],
      'var-nakh-race': ['cat-release', 'cat-azur'],
      'var-nakh-pajama': ['cat-wip', 'cat-azur'],
    },
    assetKinds: {
      'var-anch-pajama': 'outfit',
      'var-anch-body-hi': 'part',
      'var-anch-orig-rel': 'model',
      'var-anch-moon': 'outfit',
      'var-nakh-race': 'model',
      'var-nakh-pajama': 'model',
    },
  };
}

function makeDemoSheetSvg(title: string, subtitle: string, accent: string, viewLabel: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="960" height="720" viewBox="0 0 960 720">
    <defs>
      <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color="#141923"/>
        <stop offset="100%" stop-color="#0D1118"/>
      </linearGradient>
    </defs>
    <rect width="960" height="720" fill="url(#bg)"/>
    <g stroke="#243044" stroke-width="1" opacity="0.65">
      <line x1="0" y1="120" x2="960" y2="120"/>
      <line x1="0" y1="240" x2="960" y2="240"/>
      <line x1="0" y1="360" x2="960" y2="360"/>
      <line x1="0" y1="480" x2="960" y2="480"/>
      <line x1="0" y1="600" x2="960" y2="600"/>
      <line x1="480" y1="70" x2="480" y2="650" stroke="${accent}" stroke-dasharray="6 6" opacity="0.55"/>
    </g>
    <circle cx="480" cy="210" r="46" fill="none" stroke="${accent}" stroke-width="3"/>
    <path d="M430 278 C430 258 530 258 530 278 L546 438 L414 438 Z" fill="${accent}" fill-opacity="0.16" stroke="${accent}" stroke-width="2.5"/>
    <path d="M442 438 L434 612 M518 438 L526 612 M430 292 L374 426 M530 292 L586 426" stroke="${accent}" stroke-width="3" stroke-linecap="round"/>
    <rect x="32" y="28" width="160" height="32" rx="8" fill="${accent}" fill-opacity="0.18" stroke="${accent}" stroke-opacity="0.5"/>
    <text x="112" y="49" fill="#E8F0FF" font-family="sans-serif" font-size="14" font-weight="600" text-anchor="middle">${viewLabel}</text>
    <text x="480" y="666" fill="#EDF2FA" font-family="sans-serif" font-size="22" font-weight="700" text-anchor="middle">${title}</text>
    <text x="480" y="694" fill="#8C99B2" font-family="sans-serif" font-size="14" text-anchor="middle">${subtitle}</text>
  </svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

export function buildDemoReferences(): ReferenceListResponse {
  const now = new Date().toISOString();
  const anchFront = makeDemoSheetSvg('安克雷奇 · 睡衣三视图', 'FRONT VIEW · 比例校准基准', '#38bdf8', '正面 FRONT');
  const anchSide = makeDemoSheetSvg('安克雷奇 · 睡衣三视图', 'SIDE VIEW · 褶皱与发束轮廓', '#60a5fa', '侧面 SIDE');
  const anchBack = makeDemoSheetSvg('安克雷奇 · 睡衣三视图', 'BACK VIEW · 蝴蝶结与后发分层', '#818cf8', '背面 BACK');
  const nakhOutfit = makeDemoSheetSvg('纳西莫夫 · 赛车服材质设定', '漆皮高光与拉链金属件参考', '#f59e0b', '服装细节');
  const moonHair = makeDemoSheetSvg('安克雷奇 · 舟畔共明月发型', '双辫分层走向与发饰结构', '#f472b6', '发型参考');

  return {
    references: [
      {
        assetId: 'ref-anch-turnaround',
        variantId: null,
        title: '安克雷奇 · 睡衣三视图正侧背',
        characterName: '安克雷奇',
        skinName: '睡衣',
        refType: 'turnaround',
        tags: ['三视图', '睡衣', '比例基准'],
        notes: '建模与物理下摆长度对齐基准图；头身比 1:6.5，注意肩部自然垂落。',
        categoryIds: ['cat-azur', 'cat-wip'],
        activeVersionId: 'ver-ref-anch-2',
        activeVersionLabel: 'v1.1',
        versionCount: 2,
        imageCount: 3,
        totalBytes: 4_820_000,
        coverUrl: anchFront,
        previewImages: [anchFront, anchSide],
        images: [
          {
            fileId: 'rf-anch-1',
            relPath: 'anchorage_pajama_front.png',
            fileName: 'anchorage_pajama_front.png',
            blake3Hash: '11aa22bb33cc44dd',
            rawSize: 1_650_000,
            width: 2048,
            height: 2048,
            format: 'png',
            url: anchFront,
          },
          {
            fileId: 'rf-anch-2',
            relPath: 'anchorage_pajama_side.png',
            fileName: 'anchorage_pajama_side.png',
            blake3Hash: '22bb33cc44dd55ee',
            rawSize: 1_580_000,
            width: 2048,
            height: 2048,
            format: 'png',
            url: anchSide,
          },
          {
            fileId: 'rf-anch-3',
            relPath: 'anchorage_pajama_back.png',
            fileName: 'anchorage_pajama_back.png',
            blake3Hash: '33cc44dd55ee66ff',
            rawSize: 1_590_000,
            width: 2048,
            height: 2048,
            format: 'png',
            url: anchBack,
          },
        ],
        createdAt: now,
        updatedAt: now,
      },
      {
        assetId: 'ref-nakh-outfit',
        variantId: null,
        title: '纳西莫夫 · 赛车服漆皮材质设定',
        characterName: '纳西莫夫',
        skinName: '赛车服',
        refType: 'outfit',
        tags: ['赛车服', '漆皮', '金属配饰'],
        notes: '重点参考领口拉链、袖口贴布与腿环比例。',
        categoryIds: ['cat-azur', 'cat-release'],
        activeVersionId: 'ver-ref-nakh-1',
        activeVersionLabel: 'v1.0',
        versionCount: 1,
        imageCount: 1,
        totalBytes: 2_140_000,
        coverUrl: nakhOutfit,
        previewImages: [nakhOutfit],
        images: [
          {
            fileId: 'rf-nakh-1',
            relPath: 'nakhimov_race_detail.png',
            fileName: 'nakhimov_race_detail.png',
            blake3Hash: '44dd55ee66ff77aa',
            rawSize: 2_140_000,
            width: 2560,
            height: 1600,
            format: 'png',
            url: nakhOutfit,
          },
        ],
        createdAt: now,
        updatedAt: now,
      },
      {
        assetId: 'ref-anch-hair',
        variantId: null,
        title: '舟畔共明月 · 双辫发束拆分参考',
        characterName: '安克雷奇',
        skinName: '舟畔共明月',
        refType: 'hair',
        tags: ['发型', '双辫', '物理分束'],
        notes: '前发 5 束 + 侧发 2 束 + 后发蓬松分层，避免大动作下发片撕裂。',
        categoryIds: ['cat-wip'],
        activeVersionId: 'ver-ref-hair-1',
        activeVersionLabel: 'v1.0',
        versionCount: 1,
        imageCount: 1,
        totalBytes: 1_890_000,
        coverUrl: moonHair,
        previewImages: [moonHair],
        images: [
          {
            fileId: 'rf-hair-1',
            relPath: 'moon_hair_breakdown.png',
            fileName: 'moon_hair_breakdown.png',
            blake3Hash: '55ee66ff77aa88bb',
            rawSize: 1_890_000,
            width: 1920,
            height: 1440,
            format: 'png',
            url: moonHair,
          },
        ],
        createdAt: now,
        updatedAt: now,
      },
    ],
    total: 3,
    characters: ['安克雷奇', '纳西莫夫'],
    skins: ['睡衣', '舟畔共明月', '赛车服'],
    skinsByCharacter: {
      安克雷奇: ['睡衣', '舟畔共明月'],
      纳西莫夫: ['赛车服'],
    },
    refTypes: ['turnaround', 'outfit', 'hair'],
    allTags: ['三视图', '睡衣', '比例基准', '赛车服', '漆皮', '金属配饰', '发型', '双辫', '物理分束'],
  };
}

export function buildDemoReferenceVersions(refSet: ReferenceSetDto): ReferenceVersionListResponse {
  const now = Date.now();
  const currentId = refSet.activeVersionId || `ver-${refSet.assetId}-curr`;
  const currentLabel = refSet.activeVersionLabel || 'v1.1';
  const prevId = `ver-${refSet.assetId}-prev`;
  const prevImages = refSet.images.slice(0, Math.max(1, refSet.images.length - 1));
  const versions = [
    {
      versionId: currentId,
      versionLabel: currentLabel,
      message: refSet.versionCount > 1 ? '精校背面发束与裙摆比例' : '初始导入参考图集',
      isCurrent: true,
      isRelease: true,
      imageCount: refSet.images.length,
      totalBytes: refSet.totalBytes,
      createdAt: refSet.updatedAt || new Date(now).toISOString(),
      coverUrl: refSet.coverUrl,
      fileNames: refSet.images.map((i) => i.fileName),
    },
  ];
  if (refSet.versionCount > 1) {
    versions.push({
      versionId: prevId,
      versionLabel: 'v1.0',
      message: '初版正侧两视图草稿',
      isCurrent: false,
      isRelease: false,
      imageCount: prevImages.length,
      totalBytes: prevImages.reduce((s, i) => s + i.rawSize, 0),
      createdAt: new Date(now - 86_400_000).toISOString(),
      coverUrl: prevImages[0]?.url ?? refSet.coverUrl,
      fileNames: prevImages.map((i) => i.fileName),
    });
  }
  return {
    assetId: refSet.assetId,
    variantId: refSet.variantId,
    title: refSet.title,
    characterName: refSet.characterName,
    skinName: refSet.skinName,
    activeVersionId: currentId,
    activeVersionLabel: currentLabel,
    versions,
  };
}

export function buildDemoReferenceVersionDetail(
  refSet: ReferenceSetDto,
  versionId: string,
): ReferenceVersionDetailDto {
  const list = buildDemoReferenceVersions(refSet);
  const found = list.versions.find((v) => v.versionId === versionId) ?? list.versions[0];
  const images = found.isCurrent
    ? refSet.images
    : refSet.images.slice(0, Math.max(1, refSet.images.length - 1));
  return {
    assetId: refSet.assetId,
    variantId: refSet.variantId,
    title: refSet.title,
    characterName: refSet.characterName,
    skinName: refSet.skinName,
    versionId: found.versionId,
    versionLabel: found.versionLabel,
    message: found.message,
    isCurrent: found.isCurrent,
    isRelease: found.isRelease,
    imageCount: images.length,
    totalBytes: images.reduce((s, i) => s + i.rawSize, 0),
    createdAt: found.createdAt,
    coverUrl: images[0]?.url ?? refSet.coverUrl,
    images,
  };
}

export function buildDemoSavedAssemblies(): SavedAssemblySummary[] {
  return [
    {
      assetId: 'demo-outfit-1',
      kind: 'outfit',
      name: '默认演示换装组合',
      latestCommitId: 'demo-outfit-c1',
      latestVersionLabel: 'v1.0',
      branchName: 'main',
      fileCount: 2,
      totalRawSize: 120_000_000,
      slots: [
        {
          slot: 'body',
          assetId: 'part-asset-body-ac',
          assetName: '素体基准',
          commitId: 'part-c-body-1',
          versionLabel: 'v2.1',
          level: 'L2',
        },
        {
          slot: 'hair',
          assetId: 'part-asset-moon-hair',
          assetName: '双辫披发',
          commitId: 'part-c-hair-1',
          versionLabel: 'v1.2',
          level: 'L2',
        },
      ],
      updatedAt: new Date().toISOString(),
    },
  ];
}
