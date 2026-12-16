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
} from './aiRef';

describe('aiRef formatters & HTTP-LAN-safe clipboard helper (#221)', () => {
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

  it('formats asset & version AI references with character/skin/variant and standalone/dir variants', () => {
    const variant = DEMO_LIBRARY.characters[0].skins[2].variants[0];
    const detail = buildDemoVariantDetail(variant.id)!;
    const version = detail.versions[0];

    const assetRef = formatAssetRef(variant, { assetKind: 'outfit' });
    expect(assetRef).toBe(
      `mmd-vault://asset/${variant.id} | ${variant.characterName} / ${variant.skinName} / ${variant.name} [kind=outfit, version=${variant.currentVersionLabel}, versionId=${variant.activeVersionId}, dir=${variant.workDir}]`,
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
    expect(standaloneAssetRef).toBe(
      'mmd-vault://asset/stage-moon-01 | 月光舞台 [kind=scene, version=v1.0, versionId=ver-stage-1]',
    );

    const verRef = formatVersionRef(variant, version, { assetKind: 'model' });
    expect(verRef).toBe(
      `mmd-vault://version/${variant.id}@${version.versionLabel} | ${variant.characterName} / ${variant.skinName} / ${variant.name} [variantId=${variant.id}, versionId=${version.id}, kind=model, dir=${variant.workDir}]`,
    );

    const verRefNoDir = formatVersionRef({ ...variant, workDir: '' }, version);
    expect(verRefNoDir).not.toContain(', dir=');
    expect(verRefNoDir).toContain(`variantId=${variant.id}, versionId=${version.id}`);
  });

  it('formats reference set, reference image (with skin, versionId, assetId, fileId, blake3), media, and part refs deterministically', () => {
    const demoRefs = buildDemoReferences();
    const refSet = demoRefs.references[0];
    const refImg = refSet.images[0];

    expect(formatReferenceSetRef(refSet)).toBe(
      `mmd-vault://reference/${refSet.assetId} | ${refSet.title} [character=${refSet.characterName}, skin=${refSet.skinName}, refType=${refSet.refType}, images=${refSet.imageCount}]`,
    );

    expect(formatReferenceSetRef({ ...refSet, skinName: '' })).toBe(
      `mmd-vault://reference/${refSet.assetId} | ${refSet.title} [character=${refSet.characterName}, refType=${refSet.refType}, images=${refSet.imageCount}]`,
    );

    expect(formatReferenceImageRef(refSet, refImg)).toBe(
      `mmd-vault://reference/${refSet.assetId}/${refImg.fileId} | ${refSet.title}/${refImg.fileName} [character=${refSet.characterName}, skin=${refSet.skinName}, refType=${refSet.refType}, assetId=${refSet.assetId}, fileId=${refImg.fileId}, blake3=${refImg.blake3Hash}]`,
    );

    expect(
      formatReferenceImageRef(refSet, refImg, { versionId: 'ver-hist-1', versionLabel: 'v1.0' }),
    ).toBe(
      `mmd-vault://reference/${refSet.assetId}@v1.0/${refImg.fileId} | ${refSet.title}/${refImg.fileName} [character=${refSet.characterName}, skin=${refSet.skinName}, refType=${refSet.refType}, assetId=${refSet.assetId}, versionId=ver-hist-1, fileId=${refImg.fileId}, blake3=${refImg.blake3Hash}]`,
    );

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
      'mmd-vault://media/motion-mei-01@v1.0 | 外部收集·动作姿势 / MEI / MEI_极乐净土 [variantId=motion-mei-01, versionId=c-media-1, kind=motion]',
    );

    const mediaNoVer = formatMediaRef({
      id: 'audio-ost-01',
      name: '港区夜曲',
      kind: 'audio',
    });
    expect(mediaNoVer).toBe(
      'mmd-vault://media/audio-ost-01 | 港区夜曲 [variantId=audio-ost-01, kind=audio]',
    );

    const part = buildDemoParts()[0];
    const partRef = formatPartRef(part);
    expect(partRef).toContain(`mmd-vault://part/${part.id} | ${part.displayName}`);
    expect(partRef).toContain(`assetId=${part.assetId}`);
    expect(partRef).toContain(`commitId=${part.commitId}`);
    expect(partRef).toContain(`source=${part.assetName} (${part.versionLabel}, PMX:${part.name})`);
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
