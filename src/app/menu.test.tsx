// @vitest-environment jsdom
// 메뉴 막대 항목 → 앱 동작 연결(runMenuAction).
import { beforeEach, describe, expect, it, vi } from "vitest";

const { printDocument, undo } = vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    convertFileSrc: (p: string, proto: string) => `${proto}://${p}`,
    // 모듈이 불러올 때 거는 이벤트 구독(plugin:event|listen)은 받아 주고, 나머지는 쓰지 않는다.
    invoke: (cmd: string) => (cmd.startsWith("plugin:event") ? Promise.resolve(0) : Promise.reject(new Error("no tauri"))),
    transformCallback: () => 0,
    unregisterCallback: () => {},
  };
  return { printDocument: vi.fn(), undo: vi.fn() };
});
vi.mock("../ipc/api", async (orig) => {
  const real = await orig<typeof import("../ipc/api")>();
  return { ...real, commands: { ...real.commands, printDocument } };
});

const { runMenuAction } = await import("./App");
const { useDocument } = await import("../stores/documentStore");
const { useAnnots } = await import("../stores/annotStore");
const { useCompressDialog } = await import("../features/compress/CompressDialog");
const { useSettings } = await import("../stores/settingsStore");

const doc = {
  id: 3,
  path: "/docs/a.pdf",
  pageCount: 5,
  pages: [],
} as unknown as import("../ipc/api").DocInfo;

beforeEach(() => {
  printDocument.mockReset().mockResolvedValue(true);
  undo.mockReset();
  useAnnots.setState({ undo } as never);
  useDocument.setState({
    tabs: [{ doc, zoom: { kind: "fitWidth" }, currentPage: 2, organize: false }],
    activeId: 3,
    sidebar: null,
  } as never);
});

describe("runMenuAction", () => {
  it("인쇄·압축·설정", () => {
    runMenuAction("print");
    expect(printDocument).toHaveBeenCalledWith(3);
    runMenuAction("compress");
    expect(useCompressDialog.getState().open).toEqual({ doc: 3, path: "/docs/a.pdf" });
    runMenuAction("settings");
    expect(useSettings.getState().dialog).toBe("settings");
  });

  it("보기: 확대·폭 맞춤·사이드바", () => {
    runMenuAction("zoom_in");
    expect(useDocument.getState().tabs[0].zoom).toEqual({ kind: "scale", value: expect.any(Number) });
    runMenuAction("fit_width");
    expect(useDocument.getState().tabs[0].zoom).toEqual({ kind: "fitWidth" });
    runMenuAction("sidebar");
    expect(useDocument.getState().sidebar).toBe("thumbs");
  });

  it("실행 취소: 문서, 입력칸에 초점이 있으면 입력칸", () => {
    runMenuAction("undo");
    expect(undo).toHaveBeenCalledWith(3, false);
    runMenuAction("redo");
    expect(undo).toHaveBeenLastCalledWith(3, true);

    const input = document.createElement("input");
    document.body.appendChild(input);
    input.focus();
    const exec = vi.fn();
    (document as unknown as { execCommand: unknown }).execCommand = exec;
    runMenuAction("undo");
    expect(exec).toHaveBeenCalledWith("undo");
    expect(undo).toHaveBeenCalledTimes(2);
    input.remove();
  });

  it("열린 문서가 없으면 문서 동작은 무시", () => {
    useDocument.setState({ tabs: [], activeId: null } as never);
    runMenuAction("print");
    expect(printDocument).not.toHaveBeenCalled();
  });
});
