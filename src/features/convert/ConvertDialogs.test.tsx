// @vitest-environment jsdom
// 변환 대화상자: 페이지 → 이미지(파일 이름·범위·형식), 이미지 → PDF(순서·설정·열기).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

const { exportPageImage, imagesToPdf, open, save, openDoc } = vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    convertFileSrc: (p: string, proto: string) => `${proto}://${p}`,
    invoke: () => Promise.reject(new Error("no tauri")),
    transformCallback: () => 0,
  };
  return { exportPageImage: vi.fn(), imagesToPdf: vi.fn(), open: vi.fn(), save: vi.fn(), openDoc: vi.fn() };
});
vi.mock("../../ipc/api", async (orig) => {
  const real = await orig<typeof import("../../ipc/api")>();
  return { ...real, commands: { ...real.commands, exportPageImage, imagesToPdf } };
});
vi.mock("@tauri-apps/plugin-dialog", () => ({ open, save }));

const { ConvertDialogs, useConvert, imageFileName } = await import("./ConvertDialogs");
const { useDocument } = await import("../../stores/documentStore");
await import("../../i18n");

beforeEach(() => {
  exportPageImage.mockReset().mockResolvedValue(undefined);
  imagesToPdf.mockReset().mockResolvedValue(undefined);
  open.mockReset();
  save.mockReset();
  openDoc.mockReset().mockResolvedValue(undefined);
  useDocument.setState({ open: openDoc } as never);
});
afterEach(() => {
  cleanup();
  act(() => useConvert.getState().close());
});

describe("이미지로 저장", () => {
  it("범위의 페이지를 고른 폴더에 저장한다", async () => {
    open.mockResolvedValue("/out");
    act(() => useConvert.getState().showExport(1, "/docs/보고서.pdf", 0, 12));
    render(<ConvertDialogs />);
    await userEvent.click(screen.getByRole("radio", { name: "JPEG" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "페이지" }), "range");
    const from = screen.getByRole("spinbutton", { name: "시작 페이지" });
    await userEvent.clear(from);
    await userEvent.type(from, "3");
    const to = screen.getByRole("spinbutton", { name: "끝 페이지" });
    await userEvent.clear(to);
    await userEvent.type(to, "4");
    await userEvent.click(screen.getByRole("button", { name: "폴더 고르고 저장…" }));
    await act(async () => {});
    expect(exportPageImage.mock.calls).toEqual([
      [1, 2, "jpeg", 150, 85, "/out/보고서-03.jpg"],
      [1, 3, "jpeg", 150, 85, "/out/보고서-04.jpg"],
    ]);
    expect(screen.getByText("2쪽을 저장했습니다: /out")).toBeTruthy();
  });

  it("파일 이름 자릿수", () => {
    expect(imageFileName("a", 0, 5, "png")).toBe("a-01.png");
    expect(imageFileName("a", 41, 120, "jpeg")).toBe("a-042.jpg");
  });
});

describe("이미지로 PDF 만들기", () => {
  it("순서를 바꾸고 만들어 연다", async () => {
    open.mockResolvedValue(["/p/a.jpg", "/p/b.png", "/p/c.jpg"]);
    save.mockResolvedValue("/p/모음");
    act(() => useConvert.getState().showCombine());
    render(<ConvertDialogs />);
    const make = screen.getByRole("button", { name: "PDF 만들기…" });
    expect(make).toHaveProperty("disabled", true);
    await userEvent.click(screen.getByRole("button", { name: "이미지 추가…" }));
    await act(async () => {});
    const list = screen.getByRole("list", { name: "이미지 목록" });
    const items = within(list).getAllByRole("listitem");
    await userEvent.click(within(items[2]).getByRole("button", { name: "위로" }));
    await userEvent.click(within(within(list).getAllByRole("listitem")[0]).getByRole("button", { name: "빼기" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "페이지 크기" }), "fit");
    await userEvent.click(make);
    await act(async () => {});
    expect(save.mock.calls[0][0].defaultPath).toBe("/p/이미지 모음.pdf");
    expect(imagesToPdf).toHaveBeenCalledWith(["/p/c.jpg", "/p/b.png"], "fit", 0, "/p/모음.pdf");
    expect(openDoc).toHaveBeenCalledWith("/p/모음.pdf");
  });
});
