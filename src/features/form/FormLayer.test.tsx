// @vitest-environment jsdom
// 양식 층: 입력·체크·라디오·콤보가 올바른 값으로 set_field를 부르는지(IPC는 가짜).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { EditState, FormField } from "../../ipc/api";

const { setField, formFields } = vi.hoisted(() => {
  // api.ts가 불러올 때 쓰는 Tauri 내부 객체(테스트에서는 없음)
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    convertFileSrc: (p: string, proto: string) => `${proto}://${p}`,
    invoke: () => Promise.reject(new Error("no tauri")),
    transformCallback: () => 0,
  };
  return { setField: vi.fn(), formFields: vi.fn() };
});
vi.mock("../../ipc/api", async (orig) => {
  const real = await orig<typeof import("../../ipc/api")>();
  return { ...real, commands: { ...real.commands, setField, formFields } };
});

const { FormLayer } = await import("./FormLayer");
const { useForm } = await import("./formStore");
const { useAnnots } = await import("../../stores/annotStore");
await import("../../i18n");

const DOC = 1;
const box = (y: number): [number, number, number, number] => [0.2, y, 0.5, y + 0.03];
const fields: FormField[] = [
  {
    id: "t",
    name: "city",
    kind: { kind: "text", multiline: false, password: false, maxLen: null, comb: false },
    value: { type: "text", value: "" },
    readOnly: false,
    required: true,
    options: [],
    widgets: [{ page: 0, bounds: box(0.1), on: null }],
    fontSize: 0,
    align: 0,
  },
  {
    id: "c",
    name: "agree",
    kind: { kind: "checkbox" },
    value: { type: "state", value: "Off" },
    readOnly: false,
    required: false,
    options: [],
    widgets: [{ page: 0, bounds: box(0.2), on: "Yes" }],
    fontSize: 0,
    align: 0,
  },
  {
    id: "r",
    name: "plan",
    kind: { kind: "radio" },
    value: { type: "state", value: "pro" },
    readOnly: false,
    required: false,
    options: [],
    widgets: [
      { page: 0, bounds: box(0.3), on: "basic" },
      { page: 0, bounds: box(0.35), on: "pro" },
    ],
    fontSize: 0,
    align: 0,
  },
  {
    id: "k",
    name: "country",
    kind: { kind: "combo", editable: false },
    value: { type: "choice", value: ["KR"] },
    readOnly: false,
    required: false,
    options: [
      { value: "KR", label: "Korea" },
      { value: "JP", label: "Japan" },
    ],
    widgets: [{ page: 0, bounds: box(0.4), on: null }],
    fontSize: 0,
    align: 0,
  },
  {
    id: "ro",
    name: "id",
    kind: { kind: "text", multiline: false, password: false, maxLen: null, comb: false },
    value: { type: "text", value: "A-001" },
    readOnly: true,
    required: false,
    options: [],
    widgets: [{ page: 0, bounds: box(0.5), on: null }],
    fontSize: 0,
    align: 0,
  },
];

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

beforeEach(() => {
  setField.mockReset().mockResolvedValue(state);
  formFields.mockReset().mockResolvedValue(fields);
  useForm.setState({ fields: { [DOC]: fields }, highlight: true });
  useAnnots.setState({ tool: "select" });
});
afterEach(cleanup);

const show = () => render(<FormLayer docId={DOC} page={0} size={{ width: 612, height: 792 }} />);

describe("FormLayer", () => {
  it("글을 쓰고 Enter로 적용한다", async () => {
    show();
    const input = screen.getByRole("textbox", { name: /city/ });
    await userEvent.click(input);
    expect(input.className).toContain("editing");
    await userEvent.keyboard("Seoul{Enter}");
    expect(setField).toHaveBeenCalledWith(DOC, "t", { type: "text", value: "Seoul" });
  });

  it("Esc는 되돌리고 적용하지 않는다", async () => {
    show();
    const input = screen.getByRole("textbox", { name: /city/ });
    await userEvent.click(input);
    await userEvent.keyboard("abc{Escape}");
    expect((input as HTMLInputElement).value).toBe("");
    fireEvent.blur(input);
    expect(setField).not.toHaveBeenCalled();
  });

  it("체크박스·라디오·콤보", async () => {
    show();
    await userEvent.click(screen.getByRole("checkbox", { name: "agree" }));
    expect(setField).toHaveBeenLastCalledWith(DOC, "c", { type: "state", value: "Yes" });
    const radios = screen.getAllByRole("radio", { name: "plan" });
    await userEvent.click(radios[0]);
    expect(setField).toHaveBeenLastCalledWith(DOC, "r", { type: "state", value: "basic" });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "country" }), "JP");
    expect(setField).toHaveBeenLastCalledWith(DOC, "k", { type: "choice", value: ["JP"] });
  });

  it("읽기 전용 필드는 없고, 다른 도구에서는 층이 없다", () => {
    show();
    expect(screen.queryByRole("textbox", { name: /^id/ })).toBeNull();
    cleanup();
    useAnnots.setState({ tool: "highlight" });
    show();
    expect(screen.queryByRole("textbox")).toBeNull();
  });
});
