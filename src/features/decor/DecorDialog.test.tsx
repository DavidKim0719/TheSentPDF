// @vitest-environment jsdom
// 워터마크·머리글/바닥글 대화상자: 입력값이 올바른 커맨드로 가는지(IPC는 가짜).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { DecorInfo, EditState } from "../../ipc/api";

const { decorInfo, setWatermark, setHeaderFooter } = vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    convertFileSrc: (p: string, proto: string) => `${proto}://${p}`,
    invoke: () => Promise.reject(new Error("no tauri")),
    transformCallback: () => 0,
  };
  return { decorInfo: vi.fn(), setWatermark: vi.fn(), setHeaderFooter: vi.fn() };
});
vi.mock("../../ipc/api", async (orig) => {
  const real = await orig<typeof import("../../ipc/api")>();
  return { ...real, commands: { ...real.commands, decorInfo, setWatermark, setHeaderFooter } };
});

const { DecorDialog, useDecorDialog, today } = await import("./DecorDialog");
await import("../../i18n");

const state: EditState = {
  revision: 2,
  dirty: true,
  canUndo: true,
  canRedo: false,
  pages: [],
  annotations: [],
  path: "/x.pdf",
  doc: null,
};
const empty: DecorInfo = {
  watermark: null,
  headerFooter: null,
  fileWatermark: false,
  fileHeaderFooter: false,
  fileWatermarkSettings: null,
  fileHeaderFooterSettings: null,
};

beforeEach(() => {
  decorInfo.mockReset().mockResolvedValue(empty);
  setWatermark.mockReset().mockResolvedValue(state);
  setHeaderFooter.mockReset().mockResolvedValue(state);
});
afterEach(() => {
  cleanup();
  act(() => useDecorDialog.getState().close());
});

async function show(tab?: "watermark" | "headerFooter") {
  act(() => useDecorDialog.getState().show(1, tab));
  render(<DecorDialog />);
  await act(async () => {}); // decorInfo
}

describe("DecorDialog", () => {
  it("글자 워터마크를 적용하고 닫는다", async () => {
    await show();
    const apply = screen.getByRole("button", { name: "적용" });
    expect(apply).toHaveProperty("disabled", true);
    expect(screen.getByRole("button", { name: "워터마크 지우기" })).toHaveProperty("disabled", true);
    await userEvent.type(screen.getByRole("textbox", { name: "글" }), "대외비");
    await userEvent.click(apply);
    expect(setWatermark).toHaveBeenCalledTimes(1);
    const [doc, wm] = setWatermark.mock.calls[0];
    expect(doc).toBe(1);
    expect(wm).toMatchObject({ text: "대외비", imagePath: null, rotation: 45, pages: { kind: "all" } });
    expect(useDecorDialog.getState().open).toBeNull();
  });

  it("머리글/바닥글: 쪽 번호와 범위, 오늘 날짜", async () => {
    await show("headerFooter");
    await userEvent.type(screen.getByRole("textbox", { name: "위 오른쪽" }), "{{date}");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "페이지" }), "range");
    const to = screen.getByRole("spinbutton", { name: "끝 페이지" });
    await userEvent.clear(to);
    await userEvent.type(to, "3");
    await userEvent.click(screen.getByRole("button", { name: "적용" }));
    const [, hf] = setHeaderFooter.mock.calls[0];
    expect(hf.slots[4]).toBe("{page} / {total}");
    expect(hf.slots[2]).toBe("{date}");
    expect(hf.pages).toEqual({ kind: "range", from: 1, to: 3 });
    expect(hf.date).toBe(today());
  });

  it("파일에 있던 워터마크를 알리고 지울 수 있다", async () => {
    decorInfo.mockResolvedValue({ ...empty, fileWatermark: true });
    await show();
    expect(screen.getByText(/이미 워터마크가 있습니다/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "워터마크 지우기" }));
    expect(setWatermark).toHaveBeenCalledWith(1, null);
  });

  it("저장한 파일의 설정을 채워 크기만 바꿔 다시 적용한다", async () => {
    decorInfo.mockResolvedValue({
      ...empty,
      fileWatermark: true,
      fileWatermarkSettings: {
        text: "대외비",
        imagePath: null,
        size: 60,
        color: { r: 1, g: 0, b: 0 },
        bold: true,
        opacity: 0.3,
        rotation: 45,
        scale: 0.5,
        tiled: false,
        behind: false,
        pages: { kind: "all" },
      },
    });
    await show();
    expect((screen.getByRole("textbox", { name: "글" }) as HTMLInputElement).value).toBe("대외비");
    const size = screen.getByRole("spinbutton");
    await userEvent.clear(size);
    await userEvent.type(size, "90");
    const apply = screen.getByRole("button", { name: "적용" });
    expect(apply).toHaveProperty("disabled", false);
    await userEvent.click(apply);
    expect(setWatermark.mock.calls[0][1]).toMatchObject({ text: "대외비", size: 90 });
  });

  it("적용할 수 없는 이유를 보여 준다", async () => {
    await show();
    expect(screen.getByText("적용하려면 워터마크 글을 입력하세요.")).toBeTruthy();
  });
});
