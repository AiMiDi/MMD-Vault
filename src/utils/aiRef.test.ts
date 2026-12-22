import { afterEach, describe, expect, it, vi } from 'vitest';
import { DEMO_LIBRARY, buildDemoVariantDetail } from '../data/demoData';
import { buildDemoParts, buildDemoReferences } from '../data/wave3DemoData';
import {
  copyTextToClipboard,
  formatAssetRef,
  formatMediaRef,
  formatPartRef,
  formatReferenceImageRef,
  formatReferenceSetRef,
  formatVersionRef,
  parseAiRef,
  shortenId,
} from './aiRef';

describe('aiRef compact formatters, legacy parser compatibility & HTTP-LAN-safe clipboard helper', () => {
  const originalClipboard = navigator.clipboard;
  const originalExecCommand = document.execCommand;

  afterEach(() => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      writable: true,
      value: originalClipboard,
    });
    document.execCommand = originalExecCommand;
    vi.restoreAllMocks();
  });

  it('shortens standard 36-char UUIDs to 8 hex chars and preserves non-UUID IDs verbatim', () => {
    expect(shortenId('A1B2C3D4-1111-4222-8333-1234567890AB')).toBe('a1b2c3d4');
    expect(shortenId('stage-moon-01')).toBe('stage-moon-01');
    expect(shortenId('')).toBe('');
    expect(shortenId(null)).toBe('');
  });

  it('formats compact asset & version AI references with significant context reduction', () => {
    const variant = DEMO_LIBRARY.characters[0].skins[2].variants[0];
    const detail = buildDemoVariantDetail(variant.id)!;
    const version = detail.versions[0];

    const assetRef = formatAssetRef(variant, { assetKind: 'outfit' });
    expect(assetRef).toBe(
      `mmd-vault://a/${variant.id} | ${variant.characterName}/${variant.skinName}/${variant.name} (outfit, ${variant.currentVersionLabel})`,
    );

    const standaloneAssetRef = formatAssetRef({
      ...variant,
      id: 'stage-moon-01',
      characterName: '',
      skinName: '',
      name: '月光舞台',
      assetKind: 'scene',
      currentVersionLabel: 'v1.0',
      activeVersionId: 'ver-stage-1',
      workDir: '',
    });
    expect(standaloneAssetRef).toBe('mmd-vault://a/stage-moon-01 | 月光舞台 (scene, v1.0)');

    const verRef = formatVersionRef(variant, version, { assetKind: 'model' });
    expect(verRef).toBe(
      `mmd-vault://v/${variant.id}@${version.id} | ${variant.characterName}/${variant.skinName}/${variant.name}@${version.versionLabel}`,
    );

    // Real UUID scenario: verify dramatic shortening (>55% shorter than legacy format)
    const uuidVarId = 'f3e2d1c0-4a5b-4c6d-8e9f-0123456789ab';
    const uuidVerId = '98765432-10ab-4cde-89ab-fedcba987654';
    const compactUuidVer = formatVersionRef(
      { ...variant, id: uuidVarId },
      { id: uuidVerId, versionLabel: 'v1.2' },
    );
    const legacyUuidVer = `mmd-vault://version/${uuidVarId}@v1.2 | ${variant.characterName} / ${variant.skinName} / ${variant.name} [variantId=${uuidVarId}, versionId=${uuidVerId}, kind=model, dir=${variant.workDir}]`;
    expect(compactUuidVer).toContain('mmd-vault://v/f3e2d1c0@98765432 | ');
    expect(compactUuidVer.length).toBeLessThan(legacyUuidVer.length * 0.45);
  });

  it('formats compact reference set, reference image, media, and part refs and parses both compact and legacy refs', () => {
    const demoRefs = buildDemoReferences();
    const refSet = demoRefs.references[0];
    const refImg = refSet.images[0];

    expect(formatReferenceSetRef(refSet)).toBe(
      `mmd-vault://r/${refSet.assetId} | ${refSet.title} (${refSet.refType}, ${refSet.imageCount}图)`,
    );

    expect(formatReferenceImageRef(refSet, refImg)).toBe(
      `mmd-vault://r/${refSet.assetId}/${refImg.fileId} | ${refSet.title}/${refImg.fileName}`,
    );

    const histImgRef = formatReferenceImageRef(refSet, refImg, {
      versionId: '11223344-5566-4777-8888-9900aabbccdd',
      versionLabel: 'v1.0',
    });
    expect(histImgRef).toBe(
      `mmd-vault://r/${refSet.assetId}@11223344/${refImg.fileId} | ${refSet.title}@v1.0/${refImg.fileName}`,
    );

    // Real UUID reference image shortening comparison (>65% shorter than legacy format with blake3 & duplicate IDs)
    const uuidRefId = 'a1b2c3d4-e5f6-4789-8012-3456789abcde';
    const uuidFileId = 'deadbeef-1234-4567-89ab-cdef01234567';
    const blake3 = '0123456789abcdef'.repeat(4);
    const compactRefImg = formatReferenceImageRef(
      { ...refSet, assetId: uuidRefId },
      { ...refImg, fileId: uuidFileId, blake3Hash: blake3 },
    );
    const legacyRefImg = `mmd-vault://reference/${uuidRefId}/${uuidFileId} | ${refSet.title}/${refImg.fileName} [character=${refSet.characterName}, skin=${refSet.skinName}, refType=${refSet.refType}, assetId=${uuidRefId}, fileId=${uuidFileId}, blake3=${blake3}]`;
    expect(compactRefImg).toContain('mmd-vault://r/a1b2c3d4/deadbeef | ');
    expect(compactRefImg.length).toBeLessThan(legacyRefImg.length * 0.35);

    // parseAiRef supports BOTH compact and legacy references cleanly
    const parsedCompact = parseAiRef(compactRefImg);
    expect(parsedCompact).toMatchObject({
      kind: 'reference',
      isLegacy: false,
      primaryId: 'a1b2c3d4',
      versionToken: null,
      fileToken: 'deadbeef',
    });
    const parsedLegacy = parseAiRef(legacyRefImg);
    expect(parsedLegacy).toMatchObject({
      kind: 'reference',
      isLegacy: true,
      primaryId: uuidRefId,
      fileToken: uuidFileId,
      legacyFileId: uuidFileId,
    });

    const parsedLegacyHist = parseAiRef(
      `mmd-vault://reference/${uuidRefId}@v1.0/${uuidFileId} | Title/front.png [assetId=${uuidRefId}, versionId=11223344-5566-4777-8888-9900aabbccdd, fileId=${uuidFileId}]`,
    );
    expect(parsedLegacyHist).toMatchObject({
      kind: 'reference',
      isLegacy: true,
      primaryId: uuidRefId,
      versionToken: 'v1.0',
      legacyVersionId: '11223344-5566-4777-8888-9900aabbccdd',
      fileToken: uuidFileId,
    });

    const mediaWithVer = formatMediaRef(
      {
        id: 'motion-mei-01',
        name: 'MEI_极乐净土',
        characterName: '外部收集·动作姿势',
        skinName: 'MEI',
        kind: 'motion',
      },
      { id: 'c-media-1', versionLabel: 'v1.0' },
    );
    expect(mediaWithVer).toBe(
      'mmd-vault://m/motion-mei-01@c-media-1 | 外部收集·动作姿势/MEI/MEI_极乐净土@v1.0 (motion)',
    );

    const mediaNoVer = formatMediaRef({
      id: 'audio-ost-01',
      name: '港区夜曲',
      kind: 'audio',
    });
    expect(mediaNoVer).toBe('mmd-vault://m/audio-ost-01 | 港区夜曲 (audio)');

    const part = buildDemoParts()[0];
    const partRef = formatPartRef(part);
    expect(partRef).toContain(`mmd-vault://p/${part.id} | ${part.displayName}`);
    expect(partRef).toContain(`${part.slot}·${part.level}`);
    expect(partRef).not.toMatch(/[\r\n]/);
  });

  it('copies via navigator.clipboard.writeText in secure contexts', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      writable: true,
      value: { writeText },
    });

    const ok = await copyTextToClipboard('mmd-vault://asset/v-1 | Demo');
    expect(ok).toBe(true);
    expect(writeText).toHaveBeenCalledWith('mmd-vault://asset/v-1 | Demo');
  });

  it('falls back to offscreen textarea + execCommand(copy) on plain HTTP LAN when navigator.clipboard is unavailable', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      writable: true,
      value: undefined,
    });

    let copiedValue = '';
    const execMock = vi.fn().mockImplementation((cmd: string) => {
      if (cmd === 'copy') {
        const ta = document.querySelector('textarea');
        copiedValue = ta?.value ?? '';
        return true;
      }
      return false;
    });
    document.execCommand = execMock;

    const ok = await copyTextToClipboard('mmd-vault://reference/r-1/f-1 | Sheet/front.png');
    expect(ok).toBe(true);
    expect(execMock).toHaveBeenCalledWith('copy');
    expect(copiedValue).toBe('mmd-vault://reference/r-1/f-1 | Sheet/front.png');
    // Temporary offscreen textarea must be removed after copy
    expect(document.querySelector('textarea')).toBeNull();
  });

  it('falls back to execCommand(copy) when navigator.clipboard.writeText rejects', async () => {
    const writeText = vi.fn().mockRejectedValue(new Error('NotAllowedError'));
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      writable: true,
      value: { writeText },
    });
    const execMock = vi.fn().mockReturnValue(true);
    document.execCommand = execMock;

    const ok = await copyTextToClipboard('mmd-vault://part/p-1 | Hair');
    expect(ok).toBe(true);
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(execMock).toHaveBeenCalledWith('copy');
    expect(document.querySelector('textarea')).toBeNull();
  });
});
