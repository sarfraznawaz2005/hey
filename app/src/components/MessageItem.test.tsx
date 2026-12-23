import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Tooltip } from "radix-ui";
import { MessageItem } from "./MessageItem";
import { Markdown } from "./Markdown";
import type { Message } from "../lib/types";

it("<br> in a table cell is a new line; other HTML and code stay text", () => {
  const { container } = render(<Markdown text={"| Time | Steps |\n|---|---|\n| 10 min | one<br>two <BR/> three <b onclick=x>four</b> `<br>` |"} />);
  const cell = container.querySelectorAll("td")[1];
  expect(cell.querySelectorAll("br").length).toBe(2);
  expect(cell.querySelector("code")!.textContent).toBe("<br>");
  expect(cell.querySelector("b")).toBeNull();
  expect(cell.textContent).toContain('<b onclick=x>');
});

describe("thinking box", () => {
  it("grows with the text: no height limit, no scrollbars, long words wrap", () => {
    const msg: Message = { id: 1, chat_id: 1, seq: 2, role: "assistant", content: "Done.", reasoning: "step ".repeat(2000) + "https://example.com/" + "x".repeat(300), stats: { thinking_s: 12 }, versions: [], active: 0, created_at: 1 };
    const noop = () => {};
    render(<Tooltip.Provider><MessageItem msg={msg} isLast busy={false} onRegenerate={noop} onSwitch={noop} onEdit={noop} onDelete={noop} onContinue={noop} /></Tooltip.Provider>);
    fireEvent.click(screen.getByRole("button", { name: /Thought for 12.0 s/ }));
    const box = screen.getByTestId("thinking-text");
    expect(box.className).not.toMatch(/max-h|overflow-(y|x|auto|scroll)/);
    expect(box.className).toContain("whitespace-pre-wrap");
    expect(box.className).toContain("[overflow-wrap:anywhere]");
  });
});

it("the typing cursor shows only after the first words", () => {
  const noop = () => {};
  const cursor = (content: string) => {
    const msg: Message = { id: 1, chat_id: 1, seq: 2, role: "assistant", content, reasoning: null, stats: null, versions: [], active: 0, created_at: 1 };
    const { container } = render(<Tooltip.Provider><MessageItem msg={msg} streaming isLast busy onRegenerate={noop} onSwitch={noop} onEdit={noop} onDelete={noop} onContinue={noop} /></Tooltip.Provider>);
    return container.querySelector(".animate-pulse");
  };
  expect(cursor("")).toBeNull();
  expect(cursor("Rain")).toBeTruthy();
});
