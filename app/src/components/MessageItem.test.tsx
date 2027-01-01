import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Tooltip } from "radix-ui";
import { MessageItem } from "./MessageItem";
import { Markdown } from "./Markdown";
import type { Message } from "../lib/types";

afterEach(cleanup);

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

describe("the order of an answer (PLAN 79)", () => {
  const noop = () => {};
  const show = (m: Partial<Message>) => {
    const msg: Message = { id: 1, chat_id: 1, seq: 2, role: "assistant", content: "The end.", reasoning: null, stats: null, versions: [], active: 0, created_at: 1, ...m };
    return render(<Tooltip.Provider><MessageItem msg={msg} isLast busy={false} onRegenerate={noop} onSwitch={noop} onEdit={noop} onDelete={noop} onContinue={noop} /></Tooltip.Provider>).container.textContent!;
  };
  it("thoughts, texts and steps of any tool show as they came", () => {
    const t = show({ reasoning: "firstlast", stats: { thinking_s: 5, tools: ["list_dir .", "read_file a", "run_shell dir"], flow: [{ thought: 5, s: 2 }, { text: "I look." }, { tool: "list_dir ." }, { tool: "read_file a" }, { text: "Now I run it." }, { tool: "run_shell dir" }] } });
    expect(t).toMatch(/Thought for 2\.0 s.*I look\..*list_dir.*read_file.*Now I run it\..*run_shell.*Thought for 3\.0 s.*The end\./s);
    expect(screen.getAllByRole("list", { name: "Tool steps" })).toHaveLength(2);
    fireEvent.click(screen.getByRole("button", { name: /3\.0 s/ }));
    expect(screen.getByTestId("thinking-text").textContent).toBe("last");
  });
  it("an older answer without the order looks as before", () => {
    expect(show({ content: "<thought>\nhm\n</thought>\n**Final Answer:**\n<answer>\nThe end.\n</answer>" })).toMatch(/^Thought(?! for)(?!.*(<|Final)).*The end\./s); // tags saved by an older Hey
    expect(show({ reasoning: "hm", stats: { thinking_s: 4, tools: ["list_dir .", "read_file a"] } })).toMatch(/Thought for 4\.0 s.*list_dir.*read_file.*The end\./s);
    expect(screen.getAllByRole("button", { name: /Thought for/ })).toHaveLength(1);
  });
  it("a picture made between steps shows once", () => {
    const link = "![fox](hey-image:a.png)";
    show({ content: `${link}\n\nDone.`, stats: { tools: ["generate_image: fox"], flow: [{ tool: "generate_image: fox" }, { text: link }] } });
    expect(screen.getAllByText(/picture a\.png is not|fox/).length).toBeGreaterThan(0);
    expect(screen.queryAllByTestId("picture").length + screen.queryAllByText(/a\.png is not/).length).toBe(1);
  });
});

it("an answer has one copy button, only an icon, and it copies plain text", async () => {
  const noop = () => {};
  let copied = "";
  Object.assign(navigator, { clipboard: { writeText: async (t: string) => { copied = t; } } });
  const msg: Message = { id: 1, chat_id: 1, seq: 2, role: "assistant", content: "**Bold** and `code`", reasoning: null, stats: null, versions: [], active: 0, created_at: 1 };
  render(<Tooltip.Provider><MessageItem msg={msg} isLast busy={false} onRegenerate={noop} onSwitch={noop} onEdit={noop} onDelete={noop} onContinue={noop} /></Tooltip.Provider>);
  const all = screen.getAllByRole("button", { name: /^Copy/ });
  expect(all).toHaveLength(1);
  expect(all[0].textContent).toBe("");
  fireEvent.click(all[0]);
  await screen.findByRole("button", { name: "Copied" });
  expect(copied).toBe("Bold and code");
});
