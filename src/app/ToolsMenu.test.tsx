// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import "../i18n";
import { ToolsMenu } from "./ToolsMenu";

afterEach(cleanup);

describe("ToolsMenu", () => {
  it("열고 항목을 고르면 그 동작을 부르고 닫힌다", async () => {
    const run = vi.fn();
    render(<ToolsMenu run={run} />);
    const btn = screen.getByRole("button", { name: /도구/ });
    expect(btn.getAttribute("aria-expanded")).toBe("false");
    await userEvent.click(btn);
    const items = screen.getAllByRole("menuitem").map((b) => b.textContent);
    expect(items).toEqual(["워터마크·머리글", "보안", "글자 인식", "압축", "이미지로 저장", "이미지로 PDF 만들기", "인쇄…"]);
    await userEvent.click(screen.getByRole("menuitem", { name: "인쇄…" }));
    expect(run).toHaveBeenCalledWith("print");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("Esc·바깥 누르기로 닫고, 화살표로 옮긴다", async () => {
    render(<ToolsMenu run={vi.fn()} />);
    await userEvent.click(screen.getByRole("button", { name: /도구/ }));
    expect(document.activeElement?.textContent).toBe("워터마크·머리글");
    fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowDown" });
    expect(document.activeElement?.textContent).toBe("보안");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /도구/ }));
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});
