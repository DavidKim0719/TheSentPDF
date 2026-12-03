// @vitest-environment jsdom
// 보안 대화상자와 가리기 층: 입력이 올바른 커맨드로 가는지(IPC는 가짜).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { EditState, SecurityInfo } from "../../ipc/api";

const { securityInfo, setSecurity, redact } = vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    convertFileSrc: (p: string, proto: string) => `${proto}://${p}`,
    invoke: () => Promise.reject(new Error("no tauri")),
    transformCallback: () => 0,
  };
  return { securityInfo: vi.fn(), setSecurity: vi.fn(), redact: vi.fn() };
});
vi.mock("../../ipc/api", async (orig) => {
  const real = await orig<typeof import("../../ipc/api")>();
  return { ...real, commands: { ...real.commands, securityInfo, setSecurity, redact } };
});

const { SecurityDialog, useSecurityDialog } = await import("./SecurityDialog");
const { RedactLayer } = await import("../redact/RedactLayer");
const { useAnnots } = await import("../../stores/annotStore");
await import("../../i18n");

const state: EditState = {
  revision: 1,
  dirty: true,
  canUndo: true,
  canRedo: false,
  pages: [0],
  annotations: [],
  path: "/x.pdf",
  doc: null,
};
const plain: SecurityInfo = { encrypted: false, pending: { kind: "keep" } };

beforeEach(() => {
  securityInfo.mockReset().mockResolvedValue(plain);
  setSecurity.mockReset().mockResolvedValue(state);
  redact.mockReset().mockResolvedValue({ state, leftover: 0 });
});
afterEach(() => {
  cleanup();
  act(() => useSecurityDialog.getState().close());
});

async function show() {
  act(() => useSecurityDialog.getState().show(1));
  render(<SecurityDialog />);
  await act(async () => {});
}

describe("SecurityDialog", () => {
  it("여는 암호와 권한을 정한다", async () => {
    await show();
    const apply = screen.getByRole("button", { name: "적용(저장할 때)" });
    expect(apply).toHaveProperty("disabled", true);
    await userEvent.type(screen.getByLabelText("여는 암호"), "비밀1");
    expect(screen.getByText("여는 암호와 확인이 다릅니다.")).toBeTruthy();
    await userEvent.type(screen.getByLabelText("여는 암호 확인"), "비밀1");
    await userEvent.click(screen.getByRole("checkbox", { name: "글·이미지 복사" }));
    await userEvent.click(apply);
    expect(setSecurity).toHaveBeenCalledWith(1, {
      kind: "set",
      userPassword: "비밀1",
      ownerPassword: "",
      allowPrint: true,
      allowCopy: false,
      allowEdit: true,
      allowAnnotate: true,
    });
  });

  it("권한만 제한하려면 권한 암호가 필요하다", async () => {
    await show();
    await userEvent.click(screen.getByRole("checkbox", { name: "인쇄" }));
    expect(screen.getByText("권한만 제한하려면 권한 암호가 필요합니다.")).toBeTruthy();
    await userEvent.type(screen.getByLabelText("권한 암호"), "owner");
    expect(screen.getByRole("button", { name: "적용(저장할 때)" })).toHaveProperty("disabled", false);
  });

  it("암호가 있는 문서는 암호를 없앨 수 있다", async () => {
    securityInfo.mockResolvedValue({ encrypted: true, pending: { kind: "keep" } });
    await show();
    expect(screen.getByText("이 문서는 암호로 보호되어 있습니다.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "암호 없애기" }));
    expect(setSecurity).toHaveBeenCalledWith(1, { kind: "remove" });
  });
});

describe("RedactLayer", () => {
  it("끌어서 표시하고, 적용하면 한꺼번에 가린다", async () => {
    const { RedactTools, useRedact } = await import("../redact/RedactLayer");
    const api = await import("../../ipc/api");
    const many = vi.spyOn(api.commands, "redactMany").mockResolvedValue({ state, leftover: 0 });
    useAnnots.setState({ tool: "redact", error: null });
    render(
      <>
        <RedactTools doc={1} />
        <RedactLayer docId={1} page={2} />
      </>,
    );
    const layer = screen.getByRole("application");
    layer.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 100, right: 200, bottom: 100, x: 0, y: 0, toJSON: () => ({}) });
    fireEvent.mouseDown(layer, { button: 0, clientX: 20, clientY: 10 });
    fireEvent.mouseMove(window, { clientX: 120, clientY: 60 });
    fireEvent.mouseUp(window, { clientX: 120, clientY: 60 });
    await act(async () => {});
    expect(redact).not.toHaveBeenCalled();
    expect(useRedact.getState().marks[1][2]).toEqual([[0.1, 0.1, 0.6, 0.6]]);
    await userEvent.click(screen.getByRole("button", { name: "가리기 적용 (1)" }));
    await act(async () => {});
    expect(many).toHaveBeenCalledWith(1, [{ page: 2, rects: [[0.1, 0.1, 0.6, 0.6]] }]);
    expect(useRedact.getState().marks[1]).toBeUndefined();
  });

  it("낱말을 찾아 표시하고, 표시를 눌러 뺄 수 있다", async () => {
    const { RedactTools, useRedact } = await import("../redact/RedactLayer");
    const api = await import("../../ipc/api");
    vi.spyOn(api.commands, "findForRedaction").mockResolvedValue([
      { page: 2, rects: [[0.1, 0.1, 0.2, 0.12], [0.3, 0.1, 0.4, 0.12]] },
    ]);
    useRedact.getState().clear(1);
    useAnnots.setState({ tool: "redact", error: null });
    render(
      <>
        <RedactTools doc={1} />
        <RedactLayer docId={1} page={2} />
      </>,
    );
    await userEvent.type(screen.getByRole("searchbox", { name: "찾아서 표시할 낱말" }), "비밀");
    await userEvent.click(screen.getByRole("button", { name: "모두 표시" }));
    await act(async () => {});
    expect(screen.getByText("2곳 표시함")).toBeTruthy();
    const marks = screen.getAllByRole("button", { name: "이 표시 빼기" });
    expect(marks).toHaveLength(2);
    fireEvent.mouseDown(marks[0]);
    expect(useRedact.getState().marks[1][2]).toHaveLength(1);
    expect(screen.getByRole("button", { name: "가리기 적용 (1)" })).toBeTruthy();
  });

  it("남은 글자가 있으면 알린다", async () => {
    const { applyMarks, useRedact } = await import("../redact/RedactLayer");
    const api = await import("../../ipc/api");
    vi.spyOn(api.commands, "redactMany").mockResolvedValue({ state, leftover: 3 });
    useRedact.getState().clear(1);
    useRedact.getState().add(1, 0, [[0, 0, 0.5, 0.5]]);
    useAnnots.setState({ error: null });
    await applyMarks(1);
    expect(useAnnots.getState().error).toContain("3");
  });
});
