import { useState } from 'react';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { ReferenceGalleryView } from './ReferenceGalleryView';
import { buildDemoCategories, buildDemoReferences } from '../data/wave3DemoData';
import type { CategoryRecord } from '../types/models';
import { allRefs, batchPatch, filterReferences, indexReferences } from '../utils/references';

const base = buildDemoReferences().references[0];
const group = buildDemoCategories().categories[0];
const cats = [
  { ...group, id: 'root', parentId: null, name: '作品' },
  { ...group, id: 'skin', parentId: 'root', name: '冬季' },
  { ...group, id: 'hair', parentId: 'skin', name: '发型' },
];
const refs = [
  {
    ...base,
    assetId: '1',
    title: '正面图',
    characterName: ' 白芷 ',
    categoryIds: ['skin', 'hair'],
    tags: ['设定', '冬装'],
  },
  {
    ...base,
    assetId: '2',
    title: '背面图',
    characterName: '白芷',
    categoryIds: ['hair'],
    tags: ['设定', '冬装', '背面'],
  },
  { ...base, assetId: '3', title: '通用图', characterName: '', categoryIds: [], tags: [] },
];
const index = indexReferences(refs, cats);
const renderGallery = () => {
  const save = vi.fn().mockResolvedValue(base);
  const remove = vi.fn().mockResolvedValue(true);
  const createGroup = vi.fn().mockResolvedValue({ ...cats[2], id: 'new' });
  const create = vi.fn().mockResolvedValue(base);
  render(
    <ReferenceGalleryView
      references={refs}
      loading={false}
      categories={cats}
      knownCharacters={[]}
      onCreateReference={create}
      onRefresh={vi.fn()}
      onUploadImage={vi.fn()}
      onDeleteImage={vi.fn()}
      onDeleteReference={remove}
      onUpdateReference={save}
      onCreateGroup={createGroup}
    />,
  );
  return { save, create, createGroup, remove };
};
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole('button', { name }));

describe('reference organization', () => {
  it('deduplicates descendants, joins tags and searches full folder paths', () => {
    expect(index.groups.get('root')?.size).toBe(2);
    expect(index.labels.get('hair')).toBe('作品 / 冬季 / 发型');
    const { results } = filterReferences(
      refs,
      index,
      { ...allRefs, character: '白芷', category: 'root', tags: ['设定', '背面'], query: '冬季' },
      'name',
    );
    expect(results).toEqual([refs[1]]);
    expect(
      filterReferences(
        refs,
        index,
        { ...allRefs, character: '', category: '', untagged: true },
        'recent',
      ).results,
    ).toEqual([refs[2]]);
    expect(index.characters[0]).toMatchObject({ name: '白芷', sets: refs.slice(0, 2) });
  });

  it('does not lose groups or loop when parents disappear or form a cycle', () => {
    const broken = indexReferences(refs, [
      { ...cats[0], parentId: 'gone' },
      { ...cats[1], parentId: 'hair' },
      cats[2],
    ]);
    expect(broken.tree).toHaveLength(3);
    expect(broken.groups.get('hair')?.size).toBe(2);
    expect(broken.labels.get('root')).toBe('作品');
  });

  it('opens a character folder and carries group, type and tags into a new set', async () => {
    const { create } = renderGallery();
    click(/白芷.*组/);
    expect(screen.queryByText('通用图')).toBeNull();
    click('分组');
    fireEvent.click(screen.getByTitle('作品 / 冬季'));
    click('标签');
    fireEvent.click(screen.getByTitle('冬装'));
    fireEvent.click(screen.getByTitle('背面'));
    expect(screen.queryByText('正面图')).toBeNull();
    expect(screen.getByText('背面图')).toBeVisible();
    fireEvent.click(within(screen.getByTestId('reference-type-filters')).getByText('三视图'));
    click('新建 / 上传参考图');
    const modal = within(screen.getByTestId('create-reference-modal'));
    fireEvent.change(modal.getByLabelText('图集标题'), { target: { value: '补充图' } });
    fireEvent.submit(modal.getByLabelText('图集标题').closest('form')!);
    await waitFor(() =>
      expect(create).toHaveBeenCalledWith(
        expect.objectContaining({
          characterName: '白芷',
          categoryIds: ['skin'],
          tags: ['冬装', '背面'],
          refType: 'turnaround',
        }),
        [],
        expect.any(Function),
      ),
    );
  });

  it('creates a nested group from the current location', async () => {
    const { createGroup } = renderGallery();
    click('分组');
    fireEvent.click(screen.getByTitle('作品'));
    click('新建分组');
    fireEvent.change(screen.getByLabelText('分组名称'), { target: { value: '春季' } });
    click('创建分组');
    await waitFor(() =>
      expect(createGroup).toHaveBeenCalledWith(
        expect.objectContaining({ name: '春季', parentId: 'root' }),
      ),
    );
  });

  it('keeps previous assignments and only sends changed metadata', () => {
    const edits = { group: 'hair', tags: '冬装,设定', character: '', type: '' };
    expect(batchPatch(refs[0], edits)).toEqual({});
    expect(batchPatch(refs[0], { ...edits, group: 'root', tags: '冬装，原创、原创' })).toEqual({
      categoryIds: ['skin', 'hair', 'root'],
      tags: ['设定', '冬装', '原创'],
    });
  });

  it('applies only to visible items, keeps failures selected, and retries just those', async () => {
    const { save } = renderGallery();
    save.mockResolvedValueOnce(null);
    click(/白芷.*组/);
    click('多选');
    click('全选当前结果');
    click('批量整理');
    fireEvent.change(screen.getByLabelText('追加标签'), { target: { value: '校对' } });
    click('应用到 2 个图集');
    await screen.findByText(/1 组保存失败/);
    expect(save).toHaveBeenCalledTimes(2);
    expect(save.mock.calls.map((c) => c[0])).toEqual(['1', '2']);
    expect(screen.getByTestId('reference-card-1')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('reference-card-2')).toHaveAttribute('aria-pressed', 'false');
    click('批量整理');
    fireEvent.change(screen.getByLabelText('设为角色'), { target: { value: '玫瑰' } });
    click('应用到 1 个图集');
    await screen.findByText('已整理 1 个图集');
    expect(save).toHaveBeenLastCalledWith('1', { characterName: '玫瑰' }, true);
  });
  it('requires confirmation and only deletes selected sets', async () => {
    const { remove } = renderGallery();
    click(/白芷.*组/);
    click('多选');
    click('选择图集 正面图');
    click('删除所选');
    expect(screen.getByRole('dialog')).toHaveTextContent('正面图');
    expect(screen.getByRole('dialog')).not.toHaveTextContent('背面图');
    click('取消');
    expect(remove).not.toHaveBeenCalled();
    click('删除所选');
    click('永久删除');
    await screen.findByText('已删除 1 个图集');
    expect(remove).toHaveBeenCalledExactlyOnceWith('1');
  });

  it('renames built-in reference category ("服装细节" -> "手办参考"), preserves associations/filtering/search, and persists across remount', async () => {
    const outfitRefs = [
      { ...refs[0], refType: 'turnaround' as const },
      {
        ...base,
        assetId: 'outfit-1',
        title: '白芷礼服实拍',
        characterName: '白芷',
        refType: 'outfit' as const,
        categoryIds: ['skin'],
        tags: ['实拍'],
      },
    ];
    let persistedLabels: Record<string, string> = {};
    const updateLabels = vi.fn(async (next: Record<string, string>) => {
      persistedLabels = { ...next };
      return persistedLabels;
    });

    function StatefulGallery() {
      const [labels, setLabels] = useState<Record<string, string>>(() => ({ ...persistedLabels }));
      return (
        <ReferenceGalleryView
          references={outfitRefs}
          loading={false}
          categories={cats}
          knownCharacters={['白芷']}
          refTypeLabels={labels}
          onUpdateRefTypeLabels={async (next) => {
            const saved = await updateLabels(next);
            setLabels(saved);
            return saved;
          }}
          onCreateReference={vi.fn().mockResolvedValue(base)}
          onRefresh={vi.fn()}
          onUploadImage={vi.fn()}
          onDeleteImage={vi.fn()}
          onUpdateReference={vi.fn().mockResolvedValue(base)}
        />
      );
    }

    const firstRender = render(<StatefulGallery />);
    const typeFilters = within(screen.getByTestId('reference-type-filters'));
    expect(typeFilters.getByRole('button', { name: /服装细节/ })).toBeVisible();

    fireEvent.click(screen.getByTestId('reference-edit-type-labels-btn'));
    const modal = within(screen.getByTestId('reference-type-labels-modal'));
    const outfitInput = modal.getByTestId('ref-type-label-input-outfit');

    // Empty name validation
    fireEvent.change(outfitInput, { target: { value: '   ' } });
    fireEvent.click(modal.getByTestId('reference-type-labels-save-btn'));
    expect(modal.getByRole('alert')).toHaveTextContent('不能为空');
    expect(updateLabels).not.toHaveBeenCalled();

    // Duplicate name validation
    fireEvent.change(outfitInput, { target: { value: '三视图' } });
    fireEvent.click(modal.getByTestId('reference-type-labels-save-btn'));
    expect(modal.getByRole('alert')).toHaveTextContent('重复');
    expect(updateLabels).not.toHaveBeenCalled();

    // Valid rename: 服装细节 -> 手办参考
    fireEvent.change(outfitInput, { target: { value: '手办参考' } });
    fireEvent.click(modal.getByTestId('reference-type-labels-save-btn'));

    await waitFor(() =>
      expect(updateLabels).toHaveBeenCalledWith(expect.objectContaining({ outfit: '手办参考' })),
    );
    await waitFor(() => expect(screen.queryByTestId('reference-type-labels-modal')).toBeNull());

    // Filter bar updates immediately and keeps existing outfit set matched
    const updatedFilters = within(screen.getByTestId('reference-type-filters'));
    expect(updatedFilters.queryByRole('button', { name: /服装细节/ })).toBeNull();
    const renamedBtn = updatedFilters.getByRole('button', { name: /手办参考/ });
    expect(renamedBtn).toHaveTextContent('1');
    fireEvent.click(renamedBtn);

    expect(screen.getByText('白芷礼服实拍')).toBeVisible();
    expect(screen.queryByText('正面图')).toBeNull();
    expect(screen.getByTestId('reference-card-outfit-1')).toHaveTextContent('手办参考');

    // Lightbox header badge and inline type select reflect the renamed label
    fireEvent.click(screen.getByTestId('reference-card-outfit-1'));
    const lightbox = within(screen.getByTestId('reference-lightbox'));
    expect(lightbox.getByLabelText('编辑参考类型')).toHaveValue('outfit');
    expect(
      within(lightbox.getByLabelText('编辑参考类型')).getByRole('option', { name: '手办参考' }),
    ).toBeInTheDocument();
    fireEvent.click(lightbox.getByLabelText('关闭参考图检视器'));

    // Keyword search matches the new display name
    fireEvent.click(renamedBtn);
    fireEvent.change(screen.getByLabelText('搜索参考图'), { target: { value: '手办参考' } });
    expect(screen.getByText('白芷礼服实拍')).toBeVisible();
    expect(screen.queryByText('正面图')).toBeNull();

    // Create modal reflects the renamed label
    click('新建 / 上传参考图');
    const createModal = within(screen.getByTestId('create-reference-modal'));
    expect(createModal.getByRole('button', { name: '手办参考' })).toBeVisible();
    fireEvent.click(createModal.getByLabelText('关闭新建参考图弹窗'));

    // Simulate page refresh (unmount & remount with persisted labels)
    firstRender.unmount();
    render(<StatefulGallery />);
    const reloadedFilters = within(screen.getByTestId('reference-type-filters'));
    const reloadedBtn = reloadedFilters.getByRole('button', { name: /手办参考/ });
    expect(reloadedBtn).toHaveTextContent('1');
    fireEvent.click(reloadedBtn);
    expect(screen.getByText('白芷礼服实拍')).toBeVisible();
    expect(screen.queryByText('正面图')).toBeNull();
  });

  it('renames a custom group in ReferenceDirectory while preserving associations and active filter', async () => {
    const renameSpy = vi.fn();

    function StatefulGroupGallery() {
      const [groupList, setGroupList] = useState<CategoryRecord[]>(cats);
      return (
        <ReferenceGalleryView
          references={refs}
          loading={false}
          categories={groupList}
          knownCharacters={['白芷']}
          onRenameGroup={async (categoryId, name) => {
            renameSpy(categoryId, name);
            setGroupList((prev) =>
              prev.map((c) => (c.id === categoryId ? { ...c, name } : c)),
            );
          }}
          onCreateReference={vi.fn().mockResolvedValue(base)}
          onRefresh={vi.fn()}
          onUploadImage={vi.fn()}
          onDeleteImage={vi.fn()}
          onUpdateReference={vi.fn().mockResolvedValue(base)}
        />
      );
    }

    render(<StatefulGroupGallery />);
    click('分组');
    fireEvent.click(screen.getByTitle('作品 / 冬季'));
    expect(screen.getByText('正面图')).toBeVisible();
    expect(screen.queryByText('通用图')).toBeNull();

    fireEvent.click(screen.getByTestId('rename-group-btn-skin'));
    const renameModal = within(screen.getByTestId('rename-group-modal'));
    fireEvent.change(renameModal.getByLabelText('新的分组名称'), {
      target: { value: '手办分组' },
    });
    fireEvent.click(renameModal.getByRole('button', { name: '保存名称' }));

    await waitFor(() => expect(renameSpy).toHaveBeenCalledWith('skin', '手办分组'));
    await waitFor(() => expect(screen.queryByTestId('rename-group-modal')).toBeNull());
    expect(screen.getByTitle('作品 / 手办分组')).toBeVisible();
    expect(screen.getByText('正面图')).toBeVisible();
    expect(screen.queryByText('通用图')).toBeNull();
  });
});
