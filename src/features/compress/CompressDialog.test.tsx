// @vitest-environment jsdom
// 압축 대화상자: 단계마다 미리 계산하고, 고른 경로로 저장하는지.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { CompressReport } from "../../ipc/api";

const { compressPreview, compressSave, save } = vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    convertFileSrc: (p: string, proto: string) => `${proto}://${p}`,
    invoke: () => Promise.reject(new Error("no tauri")),
    transformCallback: () => 0,
  };
  return { compressPreview: vi.fn(), compressSave: vi.fn(), save: vi.fn() };
});
vi.mock("../../ipc/api", async (orig) => {
  const real = await orig<typeof import("../../ipc/api")>();
  return { ...real, commands: { ...real.commands, compressPreview, compressSave } };
});
vi.mock("@tauri-apps/plugin-dialog", () => ({ save, open: vi.fn() }));

const { CompressDialog, useCompressDialog, formatBytes, compressedPath } = await import("./CompressDialog");
await import("../../i18n");

const report = (compressed: number): CompressReport => ({ original: 4 * 1024 * 1024, compressed, images: 3, duplicates: 1 });

beforeEach(() => {
  compressPreview.mockReset().mockImplementation(async (_d: number, level: string) =>
    report(level === "high" ? 512 * 1024 : 2 * 1024 * 1024),
  );
  compressSave.mockReset().mockResolvedValue(report(512 * 1024));
  save.mockReset().mockResolvedValue("/tmp/out/작은파일");
});
afterEach(() => {
  cleanup();
  act(() => useCompressDialog.getState().close());
});

async function show() {
  act(() => useCompressDialog.getState().show(1, "/docs/보고서.pdf"));
  render(<CompressDialog />);
  await act(async () => {});
}

describe("CompressDialog", () => {
  it("단계마다 줄어든 크기를 보여 주고 저장한다", async () => {
    await show();
    expect(compressPreview).toHaveBeenLastCalledWith(1, "medium");
    expect(screen.getByText("4.0 MB → 약 2.0 MB (50% 줄어듦)")).toBeTruthy();
    await userEvent.click(screen.getByRole("radio", { name: /높음/ }));
    await act(async () => {});
    expect(screen.getByText("4.0 MB → 약 512 KB (88% 줄어듦)")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "다른 이름으로 저장…" }));
    await act(async () => {});
    expect(save.mock.calls[0][0].defaultPath).toBe("/docs/보고서-압축.pdf");
    expect(compressSave).toHaveBeenCalledWith(1, "high", "/tmp/out/작은파일.pdf");
    expect(screen.getByText(/저장했습니다: 작은파일.pdf/)).toBeTruthy();
  });

  it("더 줄일 수 없으면 저장할 수 없다", async () => {
    compressPreview.mockResolvedValue({ original: 1000, compressed: 1000, images: 0, duplicates: 0 });
    await show();
    expect(screen.getByText(/더 줄일 수 없습니다/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "다른 이름으로 저장…" })).toHaveProperty("disabled", true);
  });

  it("크기·경로 표시", () => {
    expect(formatBytes(900)).toBe("900 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(25 * 1024 * 1024)).toBe("25 MB");
    expect(compressedPath("/a/b.PDF", "압축")).toBe("/a/b-압축.pdf");
  });
});
