import { afterEach, expect, it, vi } from 'vitest';
import { render, fireEvent, screen } from '@testing-library/react';
import { ActorPicker } from './ActorPicker';
import type { ActorSource } from '../preview/actorFiles';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('opens a local model folder, preserves texture paths, and switches PMX files without upload', async () => {
  const send = vi.fn();
  vi.stubGlobal('fetch', send);
  const setSource = vi.fn<(s: ActorSource | null) => void>();
  const picker = (source: ActorSource | null) => (
    <ActorPicker models={[]} source={source} setSource={setSource} />
  );
  const view = render(picker(null));
  const dialog = screen.getByRole('dialog', { hidden: true }) as HTMLDialogElement;
  dialog.showModal = () => dialog.setAttribute('open', '');
  dialog.close = () => dialog.removeAttribute('open');
  fireEvent.click(screen.getByRole('button', { name: '选择 PMX' }));
  fireEvent.click(screen.getByRole('button', { name: '本机文件夹' }));
  const folder = dialog.querySelector('input[webkitdirectory]')!;
  const files = ['a/full.pmx', 'a/lite.pmx', 'a/textures/a.png', 'a/notes.txt'].map((path) => {
    const f = new File([new Uint8Array([80, 77, 88, 32])], path.split('/').at(-1)!);
    Object.defineProperty(f, 'webkitRelativePath', { value: path });
    return f;
  });
  fireEvent.change(folder, { target: { files } });
  const source = setSource.mock.calls[0][0]!;
  expect(source.model.relPath).toBe('a/full.pmx');
  expect(source.files.map((f) => f.relPath)).toEqual([
    'a/full.pmx',
    'a/lite.pmx',
    'a/textures/a.png',
  ]);
  const bytes = await source.model.read(new AbortController().signal);
  expect(Array.from(new Uint8Array(bytes))).toEqual([80, 77, 88, 32]);
  view.rerender(picker(source));
  fireEvent.change(screen.getByRole('combobox', { name: 'PMX 文件' }), { target: { value: '1' } });
  expect(setSource.mock.calls[1][0]?.model.relPath).toBe('a/lite.pmx');
  expect(send).not.toHaveBeenCalled();
});
