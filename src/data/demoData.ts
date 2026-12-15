import type {
  AppSettings,
  AssetGraphResponse,
  CommitManifestResponse,
  CompatibilityPreviewRequest,
  CompatibilityPreviewResponse,
  DownloadPlanRequest,
  DownloadPlanResponse,
  LibraryTreeResponse,
  MergePreviewResponse,
  RestorePlanRequest,
  RestorePlanResponse,
  StorageStatsResponse,
  TextureItem,
  VariantDetailResponse,
  VersionCompareResponse,
  VersionFile,
  VersionRecord,
  WorkspaceActionPlanRequest,
  WorkspaceActionPlanResponse,
  WorkspaceStatusResponse,
} from '../types/models';

const now = Date.now();
const hoursAgo = (h: number) => new Date(now - h * 3600_000).toISOString();
const daysAgo = (d: number) => new Date(now - d * 86400_000).toISOString();

export const DEMO_SETTINGS: AppSettings = {
  workspaceRoot: 'F:\\blender',
  vaultRoot: 'F:\\blender\\.model-vault',
  blenderPath: 'E:\\Program Files\\Blender Foundation\\Blender 5.3\\blender.exe',
  pmxEditorPath: 'E:\\Program Files\\PmxEditor\\PmxEditor_x64.exe',
  mdPath: 'E:\\Program Files\\Marvelous Designer Personal\\MarvelousDesigner_Personal.exe',
  pythonPath: 'C:\\Users\\aimidi\\miniconda3\\python.exe',
  autoSafetyBackup: true,
  autoGenerateThumbnails: true,
  remoteVaultUrl: '',
  remoteApiToken: '',
  autoPushToNas: false,
};

export const DEMO_LIBRARY: LibraryTreeResponse = {
  stats: {
    totalCharacters: 2,
    totalVariants: 6,
    totalVersions: 15,
    totalBlobs: 184,
    totalLogicalBytes: 1_960_000_000,
    totalStoredBytes: 705_600_000,
    savedBytes: 1_254_400_000,
    dedupRatio: 0.64,
  },
  characters: [
    {
      id: 'char-anchorage',
      name: '安克雷奇',
      sortOrder: 0,
      notes: '主力角色系列，含素体、原皮、睡衣与舟畔共明月',
      coverPath: null,
      createdAt: daysAgo(45),
      updatedAt: hoursAgo(2),
      skins: [
        {
          id: 'skin-anch-body',
          characterId: 'char-anchorage',
          name: '素体',
          description: '通用高模素体与骨骼基准',
          sortOrder: 0,
          variants: [
            {
              id: 'var-anch-body-hi',
              skinId: 'skin-anch-body',
              characterId: 'char-anchorage',
              characterName: '安克雷奇',
              skinName: '素体',
              name: '00_安克雷奇_高模',
              workDir: 'F:\\blender\\00_安克雷奇_高模',
              activeVersionId: 'ver-anch-body-2',
              currentVersionLabel: 'v2.1',
              isRelease: true,
              versionCount: 2,
              savePointsCount: 3,
              hasSavePoints: true,
              thumbnailPath: null,
              tags: ['高模', '素体', '骨骼基准'],
              pmxStats: {
                vertexCount: 64_280,
                materialCount: 14,
                boneCount: 186,
                morphCount: 62,
                rigidBodyCount: 84,
                jointCount: 68,
                textureCount: 16,
              },
              fileCounts: {
                blend: 2,
                pmx: 1,
                texture: 16,
                md: 0,
                vmd: 1,
                thumbnail: 1,
                other: 2,
              },
              latestMessage: '修复肩部权重衰减，统一脸部法线',
              createdAt: daysAgo(40),
              updatedAt: daysAgo(3),
            },
          ],
        },
        {
          id: 'skin-anch-orig',
          characterId: 'char-anchorage',
          name: '原皮',
          description: '舰装与默认制服版本',
          sortOrder: 1,
          variants: [
            {
              id: 'var-anch-orig-rel',
              skinId: 'skin-anch-orig',
              characterId: 'char-anchorage',
              characterName: '安克雷奇',
              skinName: '原皮',
              name: '安克雷奇_正式版1',
              workDir: 'F:\\blender\\安克雷奇_正式版1',
              activeVersionId: 'ver-anch-orig-3',
              currentVersionLabel: 'v1.5',
              isRelease: true,
              versionCount: 3,
              savePointsCount: 2,
              hasSavePoints: true,
              thumbnailPath: null,
              tags: ['正式版', 'MMD', '舰装'],
              pmxStats: {
                vertexCount: 92_450,
                materialCount: 24,
                boneCount: 242,
                morphCount: 74,
                rigidBodyCount: 168,
                jointCount: 156,
                textureCount: 28,
              },
              fileCounts: {
                blend: 3,
                pmx: 2,
                texture: 28,
                md: 1,
                vmd: 2,
                thumbnail: 2,
                other: 3,
              },
              latestMessage: '定稿发布版：裙摆防穿插验证通过',
              createdAt: daysAgo(32),
              updatedAt: daysAgo(1),
            },
          ],
        },
        {
          id: 'skin-anch-pajama',
          characterId: 'char-anchorage',
          name: '睡衣',
          description: '轻薄丝绸与五圈裙摆物理实验版',
          sortOrder: 2,
          variants: [
            {
              id: 'var-anch-pajama',
              skinId: 'skin-anch-pajama',
              characterId: 'char-anchorage',
              characterName: '安克雷奇',
              skinName: '睡衣',
              name: '安克雷奇_睡衣版',
              workDir: 'F:\\blender\\安克雷奇_睡衣版',
              activeVersionId: 'ver-anch-pj-4',
              currentVersionLabel: 'v1.4',
              isRelease: true,
              versionCount: 4,
              savePointsCount: 4,
              hasSavePoints: true,
              thumbnailPath: null,
              tags: ['睡衣', '物理调校', '正式版'],
              pmxStats: {
                vertexCount: 85_210,
                materialCount: 19,
                boneCount: 218,
                morphCount: 68,
                rigidBodyCount: 152,
                jointCount: 140,
                textureCount: 22,
              },
              fileCounts: {
                blend: 2,
                pmx: 2,
                texture: 22,
                md: 2,
                vmd: 3,
                thumbnail: 1,
                other: 1,
              },
              latestMessage: '腰部物理优化，降低丝带高频抖动',
              createdAt: daysAgo(18),
              updatedAt: hoursAgo(2),
            },
          ],
        },
        {
          id: 'skin-anch-moon',
          characterId: 'char-anchorage',
          name: '共明月',
          description: '舟畔共明月礼服与长袖飘带版本',
          sortOrder: 3,
          variants: [
            {
              id: 'var-anch-moon',
              skinId: 'skin-anch-moon',
              characterId: 'char-anchorage',
              characterName: '安克雷奇',
              skinName: '共明月',
              name: '舟畔共明月',
              workDir: 'F:\\blender\\舟畔共明月',
              activeVersionId: 'ver-anch-moon-2',
              currentVersionLabel: 'v1.2',
              isRelease: false,
              versionCount: 2,
              savePointsCount: 0,
              hasSavePoints: false,
              thumbnailPath: null,
              tags: ['礼服', '飘带物理', 'WIP'],
              pmxStats: {
                vertexCount: 108_900,
                materialCount: 27,
                boneCount: 264,
                morphCount: 70,
                rigidBodyCount: 194,
                jointCount: 182,
                textureCount: 31,
              },
              fileCounts: {
                blend: 4,
                pmx: 1,
                texture: 31,
                md: 2,
                vmd: 1,
                thumbnail: 0,
                other: 2,
              },
              latestMessage: '补全袖口暗纹法线贴图与透明排序',
              createdAt: daysAgo(14),
              updatedAt: hoursAgo(9),
            },
          ],
        },
      ],
    },
    {
      id: 'char-nakhimov',
      name: '纳西莫夫',
      sortOrder: 1,
      notes: '赛车服与睡衣双皮肤线，含 MD 服装工程与物理测试 VMD',
      coverPath: null,
      createdAt: daysAgo(28),
      updatedAt: hoursAgo(5),
      skins: [
        {
          id: 'skin-nakh-race',
          characterId: 'char-nakhimov',
          name: '赛车服',
          description: '高光漆皮质感与紧身绑带版本',
          sortOrder: 0,
          variants: [
            {
              id: 'var-nakh-race',
              skinId: 'skin-nakh-race',
              characterId: 'char-nakhimov',
              characterName: '纳西莫夫',
              skinName: '赛车服',
              name: '纳西莫夫赛车服_精修',
              workDir: 'F:\\blender\\纳西莫夫赛车服_精修',
              activeVersionId: 'ver-nakh-race-2',
              currentVersionLabel: 'v1.3',
              isRelease: true,
              versionCount: 2,
              savePointsCount: 2,
              hasSavePoints: true,
              thumbnailPath: null,
              tags: ['赛车服', 'SPA高光', '正式版'],
              pmxStats: {
                vertexCount: 78_640,
                materialCount: 21,
                boneCount: 204,
                morphCount: 66,
                rigidBodyCount: 112,
                jointCount: 98,
                textureCount: 24,
              },
              fileCounts: {
                blend: 2,
                pmx: 1,
                texture: 24,
                md: 1,
                vmd: 2,
                thumbnail: 1,
                other: 0,
              },
              latestMessage: '强化皮衣 SPA 反射与拉链权重平滑',
              createdAt: daysAgo(20),
              updatedAt: hoursAgo(5),
            },
          ],
        },
        {
          id: 'skin-nakh-pajama',
          characterId: 'char-nakhimov',
          name: '睡衣',
          description: '宽松针织睡衣与双马尾物理',
          sortOrder: 1,
          variants: [
            {
              id: 'var-nakh-pajama',
              skinId: 'skin-nakh-pajama',
              characterId: 'char-nakhimov',
              characterName: '纳西莫夫',
              skinName: '睡衣',
              name: '纳西莫夫睡衣_测试版',
              workDir: 'F:\\blender\\纳西莫夫睡衣_测试版',
              activeVersionId: 'ver-nakh-pj-2',
              currentVersionLabel: 'v0.9',
              isRelease: false,
              versionCount: 2,
              savePointsCount: 1,
              hasSavePoints: true,
              thumbnailPath: null,
              tags: ['睡衣', 'WIP', '双马尾'],
              pmxStats: {
                vertexCount: 73_120,
                materialCount: 17,
                boneCount: 196,
                morphCount: 58,
                rigidBodyCount: 126,
                jointCount: 114,
                textureCount: 18,
              },
              fileCounts: {
                blend: 2,
                pmx: 1,
                texture: 18,
                md: 2,
                vmd: 1,
                thumbnail: 0,
                other: 1,
              },
              latestMessage: 'MD 导出袖口褶皱烘焙与碰撞组重排',
              createdAt: daysAgo(10),
              updatedAt: hoursAgo(16),
            },
          ],
        },
      ],
    },
  ],
};

function makeDemoFiles(prefix: string, variantId: string, versionId: string): VersionFile[] {
  return [
    {
      id: `${versionId}-f1`,
      versionId,
      relPath: `${prefix}_main.blend`,
      absSourcePath: `F:\\blender\\${prefix}\\${prefix}_main.blend`,
      role: 'blend',
      blake3Hash: '9a7c2d1f4e8810bc34219f0aa12e6b7c8d9e0f1122334455',
      rawSize: 84_210_400,
      storedSize: 41_900_200,
      mtime: hoursAgo(2),
    },
    {
      id: `${versionId}-f2`,
      versionId,
      relPath: `${prefix}.pmx`,
      absSourcePath: `F:\\blender\\${prefix}\\${prefix}.pmx`,
      role: 'pmx',
      blake3Hash: '3f118b0c72a45d9e2214ab90e1f4c76a2289d01f33445566',
      rawSize: 16_420_800,
      storedSize: 6_110_400,
      mtime: hoursAgo(2),
    },
    {
      id: `${versionId}-f3`,
      versionId,
      relPath: 'tex/body_albedo.png',
      absSourcePath: `F:\\blender\\${prefix}\\tex\\body_albedo.png`,
      role: 'texture',
      blake3Hash: '5c81a2e4410d8f2390bc12e7788a014d9f2b1c3e44556677',
      rawSize: 8_420_100,
      storedSize: 8_420_100,
      mtime: daysAgo(12),
    },
    {
      id: `${versionId}-f4`,
      versionId,
      relPath: 'tex/dress_silk_diff.png',
      absSourcePath: `F:\\blender\\${prefix}\\tex\\dress_silk_diff.png`,
      role: 'texture',
      blake3Hash: '7e29f0b18c341d7a6650fe1239a0bc71124a5e6f77889900',
      rawSize: 11_280_512,
      storedSize: 11_280_512,
      mtime: hoursAgo(4),
    },
    {
      id: `${versionId}-f5`,
      versionId,
      relPath: 'tex/hair_spec.spa',
      absSourcePath: `F:\\blender\\${prefix}\\tex\\hair_spec.spa`,
      role: 'texture',
      blake3Hash: '1a4b7c9e2f8013d5647890ab12cd34ef5678901234567890',
      rawSize: 1_240_300,
      storedSize: 980_100,
      mtime: daysAgo(10),
    },
    {
      id: `${versionId}-f6`,
      versionId,
      relPath: 'tex/eye_highlight.png',
      absSourcePath: `F:\\blender\\${prefix}\\tex\\eye_highlight.png`,
      role: 'texture',
      blake3Hash: '8b2c4d6e8f0a1b2c3d4e5f60718293a4b5c6d7e8f9012345',
      rawSize: 2_610_900,
      storedSize: 2_610_900,
      mtime: daysAgo(18),
    },
    {
      id: `${versionId}-f7`,
      versionId,
      relPath: `cloth/${prefix}_garment.zprj`,
      absSourcePath: `F:\\blender\\${prefix}\\cloth\\${prefix}_garment.zprj`,
      role: 'md',
      blake3Hash: '2d4e6f80a1b2c3d4e5f60718293a4b5c6d7e8f9012345678',
      rawSize: 48_900_000,
      storedSize: 46_200_000,
      mtime: daysAgo(4),
    },
    {
      id: `${versionId}-f8`,
      versionId,
      relPath: 'motion/skirt_physics_test.vmd',
      absSourcePath: `F:\\blender\\${prefix}\\motion\\skirt_physics_test.vmd`,
      role: 'vmd',
      blake3Hash: '6f7e8d9c0b1a2938475665748392a1b0c9d8e7f605142332',
      rawSize: 1_840_220,
      storedSize: 720_400,
      mtime: daysAgo(2),
    },
    {
      id: `${versionId}-f9`,
      versionId,
      relPath: `${variantId}_notes.txt`,
      absSourcePath: `F:\\blender\\${prefix}\\${variantId}_notes.txt`,
      role: 'other',
      blake3Hash: '0123456789abcdef0123456789abcdef0123456789abcdef',
      rawSize: 4_120,
      storedSize: 1_900,
      mtime: hoursAgo(3),
    },
  ];
}

export function buildDemoVariantDetail(variantId: string): VariantDetailResponse | null {
  for (const char of DEMO_LIBRARY.characters) {
    for (const skin of char.skins) {
      const variant = skin.variants.find((v) => v.id === variantId);
      if (!variant) continue;

      const baseStats = variant.pmxStats ?? {
        vertexCount: 85_210,
        materialCount: 19,
        boneCount: 218,
        morphCount: 68,
        rigidBodyCount: 152,
        jointCount: 140,
        textureCount: 22,
      };

      const versions: VersionRecord[] = [
        {
          id: variant.activeVersionId ?? `${variant.id}-v4`,
          variantId: variant.id,
          parentVersionId: `${variant.id}-v3`,
          branchName: 'main',
          versionLabel: variant.currentVersionLabel ?? 'v1.4',
          message: variant.latestMessage ?? '腰部物理优化，降低丝带高频抖动',
          isRelease: variant.isRelease,
          sourceType: 'snapshot',
          sourceRef: null,
          thumbnailPath: variant.thumbnailPath,
          totalRawSize: 175_527_352,
          totalStoredSize: 54_210_000,
          fileCount: 9,
          pmxStats: baseStats,
          createdAt: hoursAgo(2),
        },
        {
          id: `${variant.id}-v3`,
          variantId: variant.id,
          parentVersionId: `${variant.id}-v2`,
          branchName: 'main',
          versionLabel: 'v1.3',
          message: '五圈下摆刚体与 Joint 限位重构',
          isRelease: false,
          sourceType: 'snapshot',
          sourceRef: null,
          thumbnailPath: null,
          totalRawSize: 173_810_200,
          totalStoredSize: 49_850_000,
          fileCount: 9,
          pmxStats: {
            ...baseStats,
            vertexCount: baseStats.vertexCount - 320,
            boneCount: baseStats.boneCount - 4,
            rigidBodyCount: baseStats.rigidBodyCount - 12,
            jointCount: baseStats.jointCount - 10,
          },
          createdAt: daysAgo(1),
        },
        {
          id: `${variant.id}-v2`,
          variantId: variant.id,
          parentVersionId: `${variant.id}-v1`,
          branchName: 'physics-exp',
          versionLabel: 'v1.2',
          message: 'SavePoints 自动存档：胸部与腰部权重刷修',
          isRelease: false,
          sourceType: 'savepoints',
          sourceRef: 'SP_20261212_1840',
          thumbnailPath: null,
          totalRawSize: 169_204_100,
          totalStoredSize: 44_300_000,
          fileCount: 8,
          pmxStats: {
            ...baseStats,
            vertexCount: baseStats.vertexCount - 1_280,
            materialCount: baseStats.materialCount - 1,
            boneCount: baseStats.boneCount - 10,
            rigidBodyCount: baseStats.rigidBodyCount - 32,
            jointCount: baseStats.jointCount - 28,
            textureCount: baseStats.textureCount - 2,
          },
          createdAt: daysAgo(3),
        },
        {
          id: `${variant.id}-v1`,
          variantId: variant.id,
          parentVersionId: null,
          branchName: 'main',
          versionLabel: 'v1.1',
          message: '初始绑定导入，完成日文标准骨名映射',
          isRelease: false,
          sourceType: 'import',
          sourceRef: null,
          thumbnailPath: null,
          totalRawSize: 164_900_000,
          totalStoredSize: 112_400_000,
          fileCount: 7,
          pmxStats: {
            ...baseStats,
            vertexCount: baseStats.vertexCount - 2_400,
            materialCount: baseStats.materialCount - 2,
            boneCount: baseStats.boneCount - 18,
            rigidBodyCount: baseStats.rigidBodyCount - 48,
            jointCount: baseStats.jointCount - 44,
          },
          createdAt: daysAgo(8),
        },
      ];

      const files = makeDemoFiles(variant.name, variant.id, versions[0].id);

      return {
        variant,
        versions,
        currentFiles: files,
        workingFiles: files.map((f, idx) =>
          idx === 1
            ? {
                ...f,
                rawSize: f.rawSize + 48_120,
                blake3Hash: 'modified-working-copy-hash-991a2b3c',
                mtime: hoursAgo(0.2),
              }
            : f,
        ),
        savePoints: variant.hasSavePoints
          ? [
              {
                id: 'sp-1',
                blendPath: `${variant.workDir}\\${variant.name}_main.blend`,
                snapshotPath: `${variant.workDir}\\.savepoints\\v004.blend`,
                versionLabel: 'SP-004',
                message: '调整领口褶皱细分与 UV 展开',
                timestamp: hoursAgo(6),
                thumbnailPath: null,
                sizeBytes: 83_900_120,
              },
              {
                id: 'sp-2',
                blendPath: `${variant.workDir}\\${variant.name}_main.blend`,
                snapshotPath: `${variant.workDir}\\.savepoints\\v003.blend`,
                versionLabel: 'SP-003',
                message: '肩带骨骼权重平滑处理',
                timestamp: daysAgo(2),
                thumbnailPath: null,
                sizeBytes: 82_110_400,
              },
            ]
          : [],
      };
    }
  }
  return null;
}

export function buildDemoCompare(
  fromVersion: VersionRecord,
  toVersion: VersionRecord,
): VersionCompareResponse {
  const fromStats = fromVersion.pmxStats ?? {
    vertexCount: 83_930,
    materialCount: 18,
    boneCount: 208,
    morphCount: 66,
    rigidBodyCount: 120,
    jointCount: 112,
    textureCount: 20,
  };
  const toStats = toVersion.pmxStats ?? {
    vertexCount: 85_210,
    materialCount: 19,
    boneCount: 218,
    morphCount: 68,
    rigidBodyCount: 152,
    jointCount: 140,
    textureCount: 22,
  };

  return {
    fromVersion,
    toVersion,
    pmxDiff: {
      fromName: `${fromVersion.versionLabel}.pmx`,
      toName: `${toVersion.versionLabel}.pmx`,
      vertices: {
        before: fromStats.vertexCount,
        after: toStats.vertexCount,
        delta: toStats.vertexCount - fromStats.vertexCount,
      },
      materials: {
        before: fromStats.materialCount,
        after: toStats.materialCount,
        delta: toStats.materialCount - fromStats.materialCount,
      },
      bones: {
        before: fromStats.boneCount,
        after: toStats.boneCount,
        delta: toStats.boneCount - fromStats.boneCount,
      },
      morphs: {
        before: fromStats.morphCount,
        after: toStats.morphCount,
        delta: toStats.morphCount - fromStats.morphCount,
      },
      rigidBodies: {
        before: fromStats.rigidBodyCount,
        after: toStats.rigidBodyCount,
        delta: toStats.rigidBodyCount - fromStats.rigidBodyCount,
      },
      joints: {
        before: fromStats.jointCount,
        after: toStats.jointCount,
        delta: toStats.jointCount - fromStats.jointCount,
      },
      textures: {
        before: fromStats.textureCount,
        after: toStats.textureCount,
        delta: toStats.textureCount - fromStats.textureCount,
      },
      modifiedWeightVertices: 1_280,
      addedTextures: ['tex/ribbon_sheen.png', 'tex/lace_alpha_v2.png'],
      removedTextures: [],
      modifiedTextures: ['tex/dress_silk_diff.png', 'tex/body_albedo.png'],
      addedBones: [
        'スカート_前L_04',
        'スカート_前L_05',
        'スカート_前R_04',
        'スカート_前R_05',
        'リボン腰_L_03',
        'リボン腰_R_03',
      ],
      removedBones: ['旧腰帯_01', '旧腰帯_02'],
      addedRigidBodies: [
        '裙摆_外圈_01',
        '裙摆_外圈_02',
        '裙摆_外圈_03',
        '腰部丝带_L3',
        '腰部丝带_R3',
      ],
      removedRigidBodies: ['旧裙摆碰撞_01'],
      modifiedRigidBodyParams: [
        {
          name: '裙摆_中圈_01',
          changes: [
            { field: '质量 (mass)', before: '0.80', after: '1.15' },
            { field: '旋转阻尼 (angularDamping)', before: '0.55', after: '0.82' },
          ],
        },
        {
          name: '腰部防穿插碰撞体',
          changes: [
            { field: '碰撞组 (group)', before: '3', after: '5' },
            { field: '摩擦力 (friction)', before: '0.20', after: '0.45' },
          ],
        },
        {
          name: '双马尾_尾段_L',
          changes: [{ field: '移动阻尼 (linearDamping)', before: '0.40', after: '0.68' }],
        },
      ],
    },
    fileDiffs: [
      {
        relPath: 'model.pmx',
        role: 'pmx',
        status: 'modified',
        beforeSize: 15_920_100,
        afterSize: 16_420_800,
        beforeHash: '8a12cc9e',
        afterHash: '3f118b0c',
      },
      {
        relPath: 'tex/dress_silk_diff.png',
        role: 'texture',
        status: 'modified',
        beforeSize: 10_920_000,
        afterSize: 11_280_512,
        beforeHash: '4d20aa18',
        afterHash: '7e29f0b1',
      },
      {
        relPath: 'tex/body_albedo.png',
        role: 'texture',
        status: 'modified',
        beforeSize: 8_420_100,
        afterSize: 8_420_100,
        beforeHash: '2291bc0a',
        afterHash: '5c81a2e4',
      },
      {
        relPath: 'tex/ribbon_sheen.png',
        role: 'texture',
        status: 'added',
        beforeSize: null,
        afterSize: 3_120_800,
        beforeHash: null,
        afterHash: 'aa09f4c1',
      },
      {
        relPath: 'tex/lace_alpha_v2.png',
        role: 'texture',
        status: 'added',
        beforeSize: null,
        afterSize: 1_842_000,
        beforeHash: null,
        afterHash: 'bb44c91e',
      },
      {
        relPath: 'cloth/old_waist_backup.zpac',
        role: 'md',
        status: 'removed',
        beforeSize: 14_200_100,
        afterSize: null,
        beforeHash: '91fe302a',
        afterHash: null,
      },
      {
        relPath: 'tex/eye_highlight.png',
        role: 'texture',
        status: 'unchanged',
        beforeSize: 2_610_900,
        afterSize: 2_610_900,
        beforeHash: '8b2c4d6e',
        afterHash: '8b2c4d6e',
      },
    ],
    summary: {
      added: 2,
      removed: 1,
      modified: 3,
      unchanged: 1,
    },
  };
}

export function buildDemoTextures(): TextureItem[] {
  return [
    {
      relPath: 'tex/body_albedo.png',
      absSourcePath: null,
      blake3Hash: '5c81a2e4410d8f23',
      rawSize: 8_420_100,
      width: 4096,
      height: 4096,
      format: 'PNG',
    },
    {
      relPath: 'tex/dress_silk_diff.png',
      absSourcePath: null,
      blake3Hash: '7e29f0b18c341d7a',
      rawSize: 11_280_512,
      width: 4096,
      height: 4096,
      format: 'PNG',
    },
    {
      relPath: 'tex/hair_spec.spa',
      absSourcePath: null,
      blake3Hash: '1a4b7c9e2f8013d5',
      rawSize: 1_240_300,
      width: 1024,
      height: 1024,
      format: 'SPA',
    },
    {
      relPath: 'tex/eye_highlight.png',
      absSourcePath: null,
      blake3Hash: '8b2c4d6e8f0a1b2c',
      rawSize: 2_610_900,
      width: 2048,
      height: 2048,
      format: 'PNG',
    },
    {
      relPath: 'tex/lace_alpha_v2.png',
      absSourcePath: null,
      blake3Hash: 'bb44c91e90ab12cd',
      rawSize: 1_842_000,
      width: 2048,
      height: 2048,
      format: 'PNG',
    },
    {
      relPath: 'tex/toon_skin_soft.bmp',
      absSourcePath: null,
      blake3Hash: '66dd2211ffaa3344',
      rawSize: 196_662,
      width: 256,
      height: 256,
      format: 'BMP',
    },
  ];
}

export function buildDemoAssetGraph(variantId: string): AssetGraphResponse | null {
  const detail = buildDemoVariantDetail(variantId);
  if (!detail) return null;
  const { variant, versions } = detail;
  const vLatest = versions[0];
  const v3 = versions[1];
  const v2 = versions[2];
  const v1 = versions[3];

  const expCommitId = `${variant.id}-exp-d`;
  const mergeCommitId = vLatest.id;

  const commits = [
    {
      id: mergeCommitId,
      variantId: variant.id,
      assetId: `asset-${variant.id}`,
      parents: v3 && v2 ? [v3.id, expCommitId] : vLatest.parentVersionId ? [vLatest.parentVersionId] : [],
      branchName: 'main',
      versionLabel: vLatest.versionLabel,
      message: vLatest.message,
      isRelease: vLatest.isRelease,
      sourceType: vLatest.sourceType,
      sourceRef: vLatest.sourceRef,
      thumbnailPath: vLatest.thumbnailPath,
      totalRawSize: vLatest.totalRawSize,
      totalStoredSize: vLatest.totalStoredSize,
      fileCount: vLatest.fileCount,
      pmxStats: vLatest.pmxStats,
      availability: 'archived' as const,
      branches: ['main'],
      tags: vLatest.isRelease ? ['正式版-定稿'] : [],
      createdAt: vLatest.createdAt,
    },
    {
      id: expCommitId,
      variantId: variant.id,
      assetId: `asset-${variant.id}`,
      parents: v2 ? [v2.id] : [],
      branchName: '实验/发片优化',
      versionLabel: 'v1.2-exp1',
      message: '实验分支：后发分束刚体阻尼与无褶影测试',
      isRelease: false,
      sourceType: 'snapshot' as const,
      sourceRef: null,
      thumbnailPath: null,
      totalRawSize: 171_420_000,
      totalStoredSize: 14_200_000,
      fileCount: 9,
      pmxStats: v2?.pmxStats ?? null,
      availability: 'archived' as const,
      branches: ['实验/发片优化'],
      tags: [],
      createdAt: hoursAgo(5),
    },
    ...(v3
      ? [
          {
            id: v3.id,
            variantId: variant.id,
            assetId: `asset-${variant.id}`,
            parents: v2 ? [v2.id] : [],
            branchName: 'main',
            versionLabel: v3.versionLabel,
            message: v3.message,
            isRelease: v3.isRelease,
            sourceType: v3.sourceType,
            sourceRef: v3.sourceRef,
            thumbnailPath: v3.thumbnailPath,
            totalRawSize: v3.totalRawSize,
            totalStoredSize: v3.totalStoredSize,
            fileCount: v3.fileCount,
            pmxStats: v3.pmxStats,
            availability: 'archived' as const,
            branches: [],
            tags: [],
            createdAt: v3.createdAt,
          },
        ]
      : []),
    ...(v2
      ? [
          {
            id: v2.id,
            variantId: variant.id,
            assetId: `asset-${variant.id}`,
            parents: v1 ? [v1.id] : [],
            branchName: 'main',
            versionLabel: v2.versionLabel,
            message: v2.message,
            isRelease: v2.isRelease,
            sourceType: v2.sourceType,
            sourceRef: v2.sourceRef,
            thumbnailPath: v2.thumbnailPath,
            totalRawSize: v2.totalRawSize,
            totalStoredSize: v2.totalStoredSize,
            fileCount: v2.fileCount,
            pmxStats: v2.pmxStats,
            availability: 'archived' as const,
            branches: [],
            tags: ['基线-v1.2'],
            createdAt: v2.createdAt,
          },
        ]
      : []),
    ...(v1
      ? [
          {
            id: v1.id,
            variantId: variant.id,
            assetId: `asset-${variant.id}`,
            parents: [],
            branchName: 'main',
            versionLabel: v1.versionLabel,
            message: v1.message,
            isRelease: v1.isRelease,
            sourceType: v1.sourceType,
            sourceRef: v1.sourceRef,
            thumbnailPath: v1.thumbnailPath,
            totalRawSize: v1.totalRawSize,
            totalStoredSize: v1.totalStoredSize,
            fileCount: v1.fileCount,
            pmxStats: v1.pmxStats,
            availability: 'source_offline' as const,
            branches: [],
            tags: [],
            createdAt: v1.createdAt,
          },
        ]
      : []),
  ];

  return {
    asset: {
      id: `asset-${variant.id}`,
      kind: 'model',
      name: variant.name,
      legacyVariantId: variant.id,
      origin: 'workspace_scan',
      status: 'active',
      workspaceId: 'local-default',
      workDir: variant.workDir,
      availability: 'archived',
      createdAt: variant.createdAt,
      updatedAt: variant.updatedAt,
    },
    refs: [
      {
        id: `ref-main-${variant.id}`,
        assetId: `asset-${variant.id}`,
        kind: 'branch',
        name: 'main',
        targetVersionId: mergeCommitId,
        generation: 4,
        isProtected: false,
        createdAt: variant.createdAt,
        updatedAt: vLatest.createdAt,
      },
      {
        id: `ref-exp-${variant.id}`,
        assetId: `asset-${variant.id}`,
        kind: 'branch',
        name: '实验/发片优化',
        targetVersionId: expCommitId,
        generation: 1,
        isProtected: false,
        createdAt: hoursAgo(6),
        updatedAt: hoursAgo(5),
      },
      ...(vLatest.isRelease
        ? [
            {
              id: `ref-tag-rel-${variant.id}`,
              assetId: `asset-${variant.id}`,
              kind: 'tag' as const,
              name: '正式版-定稿',
              targetVersionId: mergeCommitId,
              generation: 1,
              isProtected: true,
              createdAt: vLatest.createdAt,
              updatedAt: vLatest.createdAt,
            },
          ]
        : []),
      ...(v2
        ? [
            {
              id: `ref-tag-base-${variant.id}`,
              assetId: `asset-${variant.id}`,
              kind: 'tag' as const,
              name: '基线-v1.2',
              targetVersionId: v2.id,
              generation: 1,
              isProtected: true,
              createdAt: v2.createdAt,
              updatedAt: v2.createdAt,
            },
          ]
        : []),
    ],
    commits,
  };
}

export function buildDemoManifest(variantId: string, commitId: string): CommitManifestResponse {
  const detail = buildDemoVariantDetail(variantId);
  const files = detail?.currentFiles ?? [];
  return {
    schemaVersion: 1,
    commitId,
    assetId: `asset-${variantId}`,
    files: files.map((f, i) => ({
      fileId: f.id || `file-${i}`,
      relPath: f.relPath,
      role: f.role,
      blake3Hash: f.blake3Hash ?? `demo-hash-${i}`,
      rawSize: f.rawSize,
      isPrimary: f.role === 'pmx' || f.role === 'blend',
      availableInVault: true,
    })),
  };
}

export function buildDemoDownloadPlan(
  variantId: string,
  req: DownloadPlanRequest,
): DownloadPlanResponse {
  const item = req.items[0];
  const manifest = buildDemoManifest(variantId, item?.commitId ?? 'demo-commit');
  let selected = manifest.files;
  if (req.scope === 'single' && item?.fileIds && item.fileIds.length > 0) {
    selected = manifest.files.filter((f) => item.fileIds!.includes(f.fileId));
  } else if (req.scope === 'with_dependencies' || req.scope === 'release_package') {
    selected = manifest.files.filter((f) => f.role === 'pmx' || f.role === 'texture');
  }
  const entries = selected.map((f) => ({
    relPath: f.relPath,
    archivePath:
      req.scope === 'compare_ab' ? `A_基准/${f.relPath}` : f.relPath,
    role: f.role,
    rawSize: f.rawSize,
    blake3Hash: f.blake3Hash,
    fileId: f.fileId,
    commitId: item?.commitId ?? null,
  }));
  if (req.scope === 'compare_ab' && req.compareWithCommitId) {
    for (const f of selected) {
      entries.push({
        relPath: f.relPath,
        archivePath: `B_对比/${f.relPath}`,
        role: f.role,
        rawSize: f.rawSize,
        blake3Hash: f.blake3Hash,
        fileId: f.fileId,
        commitId: req.compareWithCommitId,
      });
    }
  }
  return {
    planId: `demo-plan-${Date.now()}`,
    expiresAt: new Date(Date.now() + 15 * 60_000).toISOString(),
    scope: req.scope,
    format: req.format,
    totalFiles: entries.length,
    totalBytes: entries.reduce((s, e) => s + e.rawSize, 0),
    missingDependencies: [],
    collisions: [],
    warnings: [],
    entries,
  };
}

export function buildDemoMergePreview(
  assetId: string,
  sourceRefOrCommit: string,
  targetBranch: string,
): MergePreviewResponse {
  return {
    assetId,
    baseCommitId: 'base-v1.2',
    sourceCommitId: sourceRefOrCommit,
    sourceLabel: sourceRefOrCommit,
    targetBranch,
    targetHeadId: 'head-main',
    targetLabel: targetBranch,
    canAutoMerge: false,
    autoMergedFiles: [
      { relPath: 'tex/ribbon_sheen.png', role: 'texture', source: 'theirs', blake3Hash: 'aa09f4c1' },
      { relPath: 'motion/skirt_physics_test.vmd', role: 'vmd', source: 'ours', blake3Hash: '6f7e8d9c' },
    ],
    conflicts: [
      {
        relPath: 'model.pmx',
        role: 'pmx',
        baseHash: '1122aabb',
        oursHash: '3f118b0c',
        theirsHash: '9988ccdd',
        reason: '双方分支均修改了同一 PMX 文件（禁止按修改时间自动裁决）',
      },
    ],
    warnings: [],
  };
}

export function buildDemoRestorePlan(
  workDir: string,
  req: RestorePlanRequest,
  versionLabel = 'v1.2',
): RestorePlanResponse {
  const isInPlace = Boolean(req.inPlace);
  const targetDir =
    req.targetDir?.trim() ||
    (isInPlace ? workDir : `${workDir}_restore_${versionLabel}`);
  return {
    planId: `demo-restore-${Date.now()}`,
    commitId: req.commitId,
    versionLabel,
    targetDir,
    isNewDir: !isInPlace,
    isInPlace,
    requiresSafetyBackup: isInPlace,
    filesToWrite: 9,
    filesToOverwrite: isInPlace ? 4 : 0,
    untrackedPreserved: isInPlace ? 3 : 0,
    totalBytes: 175_527_352,
    warnings: isInPlace
      ? ['原位恢复将覆盖工作目录中 4 个同名跟踪文件；系统会先创建并校验安全备份快照']
      : [],
    entries: [
      { relPath: 'model_main.blend', action: isInPlace ? 'overwrite' : 'create', rawSize: 84_210_400 },
      { relPath: 'model.pmx', action: isInPlace ? 'overwrite' : 'create', rawSize: 16_420_800 },
      { relPath: 'tex/body_albedo.png', action: isInPlace ? 'unchanged' : 'create', rawSize: 8_420_100 },
    ],
  };
}

export function buildDemoWorkspaceStatus(): WorkspaceStatusResponse {
  return {
    workspace: {
      id: 'ws-local-win',
      name: 'Windows 主工作站 (F:\\blender)',
      localRoot: 'F:\\blender\\_workspace',
      vaultId: 'nas-z2pro',
      copyCount: 3,
      createdAt: daysAgo(12),
      updatedAt: hoursAgo(0.3),
    },
    nasReachable: true,
    lastVerifiedAt: hoursAgo(0.1),
    copies: [
      {
        id: 'copy-shirt-managed',
        workspaceId: 'ws-local-win',
        assetId: 'var-anch-pajama',
        assetName: '安克雷奇_睡衣版',
        characterName: '安克雷奇',
        skinName: '睡衣',
        branchName: '实验/发片优化',
        baseCommitId: 'var-anch-pajama-v2',
        baseVersionLabel: 'v1.2',
        lastRemoteHead: 'var-anch-pajama-v2',
        localDir: 'F:\\blender\\_workspace\\安克雷奇_睡衣版',
        managed: true,
        status: 'modified',
        lastVerifiedAt: hoursAgo(0.1),
        modifiedCount: 2,
        addedCount: 1,
        missingCount: 0,
        untrackedCount: 1,
        pendingOutboxCount: 1,
        shelfCount: 1,
        localBytes: 175_820_400,
        files: [
          {
            relPath: '安克雷奇_睡衣版.pmx',
            role: 'pmx',
            status: 'modified',
            materializedState: 'materialized',
            baseHash: '3f118b0c72a4',
            observedHash: '99ab2211ee01',
            baseSize: 16_420_800,
            observedSize: 16_584_120,
          },
          {
            relPath: '安克雷奇_睡衣版_main.blend',
            role: 'blend',
            status: 'modified',
            materializedState: 'materialized',
            baseHash: '9a7c2d1f4e88',
            observedHash: '77c100ff3312',
            baseSize: 84_210_400,
            observedSize: 84_920_000,
          },
          {
            relPath: 'tex/hair_highlight_v2.png',
            role: 'texture',
            status: 'added',
            materializedState: 'materialized',
            baseHash: null,
            observedHash: '1122aabbccdd',
            baseSize: null,
            observedSize: 3_840_200,
          },
          {
            relPath: 'notes_local_scratch.txt',
            role: 'other',
            status: 'untracked',
            materializedState: 'materialized',
            baseHash: null,
            observedHash: '00ff8899aabb',
            baseSize: null,
            observedSize: 1_240,
          },
          {
            relPath: 'tex/body_albedo.png',
            role: 'texture',
            status: 'synced',
            materializedState: 'materialized',
            baseHash: '5c81a2e4410d',
            observedHash: '5c81a2e4410d',
            baseSize: 8_420_100,
            observedSize: 8_420_100,
          },
        ],
      },
      {
        id: 'copy-race-synced',
        workspaceId: 'ws-local-win',
        assetId: 'var-nakh-race',
        assetName: '纳西莫夫赛车服_精修',
        characterName: '纳西莫夫',
        skinName: '赛车服',
        branchName: 'main',
        baseCommitId: 'ver-nakh-race-2',
        baseVersionLabel: 'v1.3',
        lastRemoteHead: 'ver-nakh-race-2',
        localDir: 'F:\\blender\\_workspace\\纳西莫夫赛车服_精修',
        managed: true,
        status: 'synced',
        lastVerifiedAt: hoursAgo(0.1),
        modifiedCount: 0,
        addedCount: 0,
        missingCount: 0,
        untrackedCount: 0,
        pendingOutboxCount: 0,
        shelfCount: 0,
        localBytes: 142_600_000,
        files: [
          {
            relPath: '纳西莫夫赛车服_精修.pmx',
            role: 'pmx',
            status: 'synced',
            materializedState: 'materialized',
            baseHash: 'aa2233445566',
            observedHash: 'aa2233445566',
            baseSize: 22_400_000,
            observedSize: 22_400_000,
          },
          {
            relPath: '纳西莫夫赛车服_精修.blend',
            role: 'blend',
            status: 'synced',
            materializedState: 'materialized',
            baseHash: 'bb4455667788',
            observedHash: 'bb4455667788',
            baseSize: 98_200_000,
            observedSize: 98_200_000,
          },
          {
            relPath: 'tex/suit_gloss.png',
            role: 'texture',
            status: 'synced',
            materializedState: 'materialized',
            baseHash: 'cc6677889900',
            observedHash: 'cc6677889900',
            baseSize: 22_000_000,
            observedSize: 22_000_000,
          },
        ],
      },
      {
        id: 'copy-moon-bound',
        workspaceId: 'ws-local-win',
        assetId: 'var-anch-moon',
        assetName: '舟畔共明月',
        characterName: '安克雷奇',
        skinName: '共明月',
        branchName: 'main',
        baseCommitId: 'ver-anch-moon-2',
        baseVersionLabel: 'v1.2',
        lastRemoteHead: 'ver-anch-moon-2',
        localDir: 'F:\\blender\\舟畔共明月',
        managed: false,
        status: 'nas_ahead',
        lastVerifiedAt: hoursAgo(2),
        modifiedCount: 0,
        addedCount: 0,
        missingCount: 0,
        untrackedCount: 0,
        pendingOutboxCount: 0,
        shelfCount: 0,
        localBytes: 248_900_000,
        files: [],
      },
    ],
    outbox: [
      {
        id: 'outbox-1',
        copyId: 'copy-shirt-managed',
        assetId: 'var-anch-pajama',
        assetName: '安克雷奇_睡衣版',
        commitId: 'local-c-091',
        branchName: '实验/发片优化',
        expectedHeadId: 'var-anch-pajama-v2',
        idempotencyKey: 'idem-demo-091',
        status: 'pending',
        errorCode: null,
        errorMessage: null,
        attempts: 1,
        createdAt: hoursAgo(0.5),
        updatedAt: hoursAgo(0.5),
      },
    ],
    shelves: [
      {
        id: 'shelf-1',
        copyId: 'copy-shirt-managed',
        assetId: 'var-anch-pajama',
        baseCommitId: 'var-anch-pajama-v2',
        branchName: '实验/发片优化',
        name: '发片阻尼初稿暂存',
        message: '切换主线前暂存未完成的后发刚体实验',
        fileCount: 2,
        totalBytes: 18_420_000,
        syncedToNas: false,
        files: [
          { relPath: '安克雷奇_睡衣版.pmx', role: 'pmx', rawSize: 16_580_000, blake3Hash: '8877aa11' },
          { relPath: 'motion/hair_test.vmd', role: 'vmd', rawSize: 1_840_000, blake3Hash: '4455bb22' },
        ],
        createdAt: hoursAgo(3),
      },
    ],
  };
}

export function buildDemoWorkspaceActionPlan(
  req: WorkspaceActionPlanRequest,
): WorkspaceActionPlanResponse {
  const ws = buildDemoWorkspaceStatus();
  const copy = ws.copies.find((c) => c.id === req.copyId) ?? ws.copies[0];
  const isRelease = req.action === 'release';

  if (isRelease) {
    const blockingReasons: string[] = [];
    if (!copy.managed) {
      blockingReasons.push('只读绑定的原始工程目录不允许释放本地空间，保护用户原文件');
    }
    if (copy.pendingOutboxCount > 0) {
      blockingReasons.push(`存在 ${copy.pendingOutboxCount} 条尚未在 NAS 确认的待推提交`);
    }
    if (copy.modifiedCount > 0) {
      blockingReasons.push(`存在 ${copy.modifiedCount} 个本地已修改文件未提交`);
    }
    const entries = copy.files.map((f) => {
      const eligible = copy.managed && f.status === 'synced' && copy.pendingOutboxCount === 0;
      return {
        relPath: f.relPath,
        role: f.role,
        blake3Hash: f.baseHash ?? f.observedHash ?? null,
        rawSize: f.observedSize ?? f.baseSize ?? 0,
        action: eligible ? 'release' : 'skip',
        eligible,
        nasVerified: f.status === 'synced',
        referencedByOtherCopies: 0,
        skipReason: eligible
          ? null
          : !copy.managed
            ? '非受管目录（只读绑定）'
            : f.status === 'modified'
              ? '本地已修改未提交'
              : f.status === 'untracked'
                ? '未跟踪文件（默认保留）'
                : f.status === 'added'
                  ? '新增文件未归档'
                  : '存在未推送队列',
      };
    });
    const eligibleEntries = entries.filter((e) => e.eligible);
    return {
      planId: `demo-ws-plan-${Date.now()}`,
      copyId: copy.id,
      action: 'release',
      managed: copy.managed,
      nasReachable: ws.nasReachable,
      nasCommitVerified: copy.managed && copy.pendingOutboxCount === 0,
      baseCommitId: copy.baseCommitId,
      baseVersionLabel: copy.baseVersionLabel,
      canExecute: blockingReasons.length === 0 && eligibleEntries.length > 0,
      eligibleFiles: eligibleEntries.length,
      skippedFiles: entries.length - eligibleEntries.length,
      netBytesToFree: eligibleEntries.reduce((s, e) => s + e.rawSize, 0),
      estimatedDownloadBytes: 0,
      estimatedDiskBytes: 0,
      blockingReasons,
      warnings: [],
      entries,
    };
  }

  return {
    planId: `demo-ws-plan-${Date.now()}`,
    copyId: copy.id,
    action: req.action,
    managed: copy.managed,
    nasReachable: ws.nasReachable,
    nasCommitVerified: true,
    baseCommitId: copy.baseCommitId,
    baseVersionLabel: copy.baseVersionLabel,
    canExecute: true,
    eligibleFiles: Math.max(1, copy.files.length),
    skippedFiles: 0,
    netBytesToFree: 0,
    estimatedDownloadBytes: 24_600_000,
    estimatedDiskBytes: 142_600_000,
    blockingReasons: [],
    warnings: [],
    entries: copy.files.map((f) => ({
      relPath: f.relPath,
      role: f.role,
      blake3Hash: f.baseHash ?? f.observedHash ?? null,
      rawSize: f.baseSize ?? f.observedSize ?? 0,
      action: req.action,
      eligible: true,
      nasVerified: true,
      referencedByOtherCopies: 0,
      skipReason: null,
    })),
  };
}

export function buildDemoStorageStats(): StorageStatsResponse {
  return {
    totalLogicalBytes: 10_480_000_000,
    perCharacterUniqueSumBytes: 5_120_000_000,
    globalUniqueFileBytes: 4_890_000_000,
    crossCharacterSavedBytes: 230_000_000,
    globalUniqueChunkBytes: 2_640_000_000,
    compressedPayloadBytes: 1_920_000_000,
    dbAndIndexBytes: 28_400_000,
    cacheBytes: 146_000_000,
    workspaceCopiesBytes: 567_320_400,
    totalFiles: 2_518,
    uniqueFiles: 561,
    totalChunks: 8_420,
    uniqueChunks: 2_190,
    chunkedFiles: 186,
    wholeBlobFiles: 375,
    perCharacter: [
      {
        characterName: '安克雷奇',
        variantCount: 4,
        fileCount: 1_840,
        logicalBytes: 7_420_000_000,
        uniqueBytes: 3_480_000_000,
        storedBytes: 1_310_000_000,
      },
      {
        characterName: '纳西莫夫',
        variantCount: 2,
        fileCount: 678,
        logicalBytes: 3_060_000_000,
        uniqueBytes: 1_640_000_000,
        storedBytes: 610_000_000,
      },
    ],
    measuredAt: new Date().toISOString(),
  };
}

export function buildDemoCompatibilityPreview(
  req: CompatibilityPreviewRequest,
): CompatibilityPreviewResponse {
  const isCam = req.vmdFileId.toLowerCase().includes('camera');
  if (isCam) {
    return {
      pmxFileName: '07_Moon_v1.pmx',
      vmdFileName: 'Toon_Camera.vmd',
      analyzerEngine: 'rust-native',
      parserBuild: 'scanner-pmx 0.1.0',
      isCameraOnly: true,
      isPose: false,
      notApplicable: true,
      notApplicableReason: '纯镜头动作不含角色骨骼与表情轨道，无需模型骨骼匹配。',
      boneCoveragePct: 0,
      morphCoveragePct: 0,
      totalVmdBones: 0,
      matchedBonesCount: 0,
      totalVmdMorphs: 0,
      matchedMorphsCount: 0,
      totalBoneKeyframes: 0,
      totalMorphKeyframes: 0,
      maxFrame: 240,
      matchedBones: [],
      missingBones: [],
      matchedMorphs: [],
      missingMorphs: [],
      warnings: [],
      physicsVerified: false,
      discrepancyNotes: [],
    };
  }
  return {
    pmxFileName: '07_Moon_v1.pmx',
    vmdFileName: 'StepTest.vmd',
    analyzerEngine: 'rust-native',
    parserBuild: 'scanner-pmx 0.1.0',
    isCameraOnly: false,
    isPose: false,
    notApplicable: false,
    notApplicableReason: null,
    boneCoveragePct: 93.5,
    morphCoveragePct: 100,
    totalVmdBones: 31,
    matchedBonesCount: 29,
    totalVmdMorphs: 5,
    matchedMorphsCount: 5,
    totalBoneKeyframes: 455,
    totalMorphKeyframes: 42,
    maxFrame: 240,
    matchedBones: [
      { name: 'センター', matchedBy: 'exact', targetName: 'センター', frameCount: 48 },
      { name: 'グルーブ', matchedBy: 'exact', targetName: 'グルーブ', frameCount: 42 },
      { name: '上半身', matchedBy: 'exact', targetName: '上半身', frameCount: 36 },
      { name: '左足ＩＫ', matchedBy: 'normalized', targetName: '左足IK', frameCount: 64 },
      { name: '右足ＩＫ', matchedBy: 'normalized', targetName: '右足IK', frameCount: 64 },
    ],
    missingBones: ['左足先EX', '右足先EX'],
    matchedMorphs: [
      { name: 'まばたき', matchedBy: 'exact', targetName: 'まばたき', frameCount: 16 },
      { name: 'あ', matchedBy: 'exact', targetName: 'あ', frameCount: 12 },
      { name: '笑い', matchedBy: 'exact', targetName: '笑い', frameCount: 14 },
    ],
    missingMorphs: [],
    warnings: [
      {
        kind: 'sjis_truncation',
        track: 'bone',
        name: '左親指０_補助_trunc',
        detail: 'VMD 骨骼名触及 Shift-JIS 15 字节上限，建议核对完整骨骼名映射',
      },
      {
        kind: 'alias_candidate',
        track: 'bone',
        name: '左足ＩＫ',
        detail: '通过全角/半角规范化匹配到模型骨骼「左足IK」',
      },
    ],
    physicsVerified: false,
    discrepancyNotes: [],
  };
}
