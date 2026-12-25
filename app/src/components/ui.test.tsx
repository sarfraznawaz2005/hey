// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { Tooltip } from "radix-ui";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Confirm, Modal } from "./ui";

afterEach(cleanup);
globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as never;

it("the first Esc closes a window, also when nothing in it was clicked", async () => {
  const change = vi.fn();
  render(<Tooltip.Provider><Modal open onOpenChange={change} title="A window">text</Modal></Tooltip.Provider>);
  await screen.findByRole("dialog");
  await new Promise((r) => setTimeout(r, 50)); // the first focus, and the tooltip it could open
  expect(screen.queryByRole("tooltip")).toBeNull();
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(change).toHaveBeenCalledWith(false);
});

it("a question starts on its main button, and one Esc says no", async () => {
  const change = vi.fn(), yes = vi.fn();
  render(<Tooltip.Provider><Confirm open onOpenChange={change} title="Delete it?" text="It is gone then." action="Delete" onConfirm={yes} /></Tooltip.Provider>);
  await new Promise((r) => setTimeout(r, 50));
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Delete" }));
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(change).toHaveBeenCalledWith(false);
  expect(yes).not.toHaveBeenCalled();
});
