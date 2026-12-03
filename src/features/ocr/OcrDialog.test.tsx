// @vitest-environment jsdom
// 글자 인식 대화상자: 고른 페이지를 차례로 인식하고 한 번에 넣는지, 취소하면 넣지 않는지.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { EditState, OcrPage } from "../../ipc/api";

const { scannedPages, recognizePage, applyOcr } = vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    convertFileSrc: (p: string, proto: string) => `${proto}://${p}`,
    invoke: () => Promise.reject(new Error("no tauri")),
    transformCallback: () => 0,
  };
  return { scannedPages: vi.fn(), recognizePage: vi.fn(), applyOcr: vi.fn() };
});
vi.mock("../../ipc/api", async (orig) => {
  const real = await orig<typeof import("../../ipc/api")>();
  return { ...real, commands: { ...real.commands, scannedPages, recognizePage, applyOcr } };
});

const { OcrDialog, useOcrDialog } = await import("./OcrDialog");
await import("../../i18n");

const state: EditState = {
  revision: 1,
  dirty: true,
  canUndo: true,
  canRedo: false,
  pages: [0, 2],
  annotations: [],
  path: "/x.pdf",
  doc: null,
};
const word = { text: "안녕", origin: [10, 10] as [number, number], dir: [1, 0] as [number, number], size: 12, width: 20 };

beforeEach(() => {
  scannedPages.mockReset().mockResolvedValue([0, 2]);
  recognizePage.mockReset().mockImplementation(async (_d: number, page: number): Promise<OcrPage> => ({ page, words: [word, word] }));
  applyOcr.mockReset().mockResolvedValue(state);
});
afterEach(() => {
  cleanup();
  act(() => useOcrDialog.getState().close());
});

async function show(current = 1, count = 3) {
  act(() => useOcrDialog.getState().show(1, current, count));
  render(<OcrDialog />);
  await act(async () => {});
}

describe("OcrDialog", () => {
  it("글자가 없는 페이지를 인식해 한 번에 넣는다", async () => {
    await show();
    expect(screen.getByRole("radio", { name: "글자가 없는 페이지 (2쪽)" })).toHaveProperty("checked", true);
    await userEvent.click(screen.getByRole("button", { name: "인식 시작" }));
    await act(async () => {});
    expect(recognizePage.mock.calls.map((c) => c[1])).toEqual([0, 2]);
    expect(applyOcr).toHaveBeenCalledTimes(1);
    expect(applyOcr.mock.calls[0][1]).toHaveLength(2);
    expect(screen.getByText(/2쪽에서 단어 4개를 인식했습니다/)).toBeTruthy();
  });

  it("현재 페이지만", async () => {
    await show(1);
    await userEvent.click(screen.getByRole("radio", { name: "현재 페이지 (2쪽)" }));
    expect(screen.getByText(/같은 글이 두 번 검색될 수 있습니다/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "인식 시작" }));
    await act(async () => {});
    expect(recognizePage.mock.calls.map((c) => c[1])).toEqual([1]);
  });

  it("취소하면 넣지 않는다", async () => {
    let release: () => void = () => {};
    recognizePage.mockImplementationOnce(
      (_d: number, page: number) => new Promise<OcrPage>((r) => (release = () => r({ page, words: [word] }))),
    );
    await show();
    await userEvent.click(screen.getByRole("button", { name: "인식 시작" }));
    await userEvent.click(screen.getByRole("button", { name: "취소" }));
    await act(async () => release());
    expect(applyOcr).not.toHaveBeenCalled();
  });

  it("글자 없는 페이지가 없으면 현재 페이지가 기본", async () => {
    scannedPages.mockResolvedValue([]);
    await show(0, 3);
    expect(screen.getByRole("radio", { name: "현재 페이지 (1쪽)" })).toHaveProperty("checked", true);
  });
});

describe("ScanBanner", () => {
  it("스캔 문서면 한 번 권하고, 닫으면 다시 띄우지 않는다", async () => {
    const { ScanBanner, useScan } = await import("./ScanBanner");
    const api = await import("../../ipc/api");
    const looks = vi.spyOn(api.commands, "looksScanned").mockResolvedValue(true);
    render(<ScanBanner doc={7} current={0} pageCount={3} />);
    await act(async () => {});
    expect(screen.getByText(/스캔한 문서 같습니다/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "닫기" }));
    expect(screen.queryByText(/스캔한 문서 같습니다/)).toBeNull();
    cleanup();
    render(<ScanBanner doc={7} current={0} pageCount={3} />);
    await act(async () => {});
    expect(screen.queryByText(/스캔한 문서 같습니다/)).toBeNull();
    expect(looks).toHaveBeenCalledTimes(1);
    expect(useScan.getState().dismissed[7]).toBe(true);
  });
});
