// Server-sent events reader. Comments (": loading model ...") carry Hey's load and wait notices.
export type SseEvent = { type: "comment"; text: string } | { type: "data"; data: string };

export class SseParser {
  private buf = "";

  push(chunk: string): SseEvent[] {
    this.buf += chunk.replace(/\r\n?/g, "\n");
    const out: SseEvent[] = [];
    let end: number;
    while ((end = this.buf.indexOf("\n\n")) >= 0) {
      const block = this.buf.slice(0, end);
      this.buf = this.buf.slice(end + 2);
      const data: string[] = [];
      for (const line of block.split("\n")) {
        if (line.startsWith(":")) out.push({ type: "comment", text: line.slice(1).trim() });
        else if (line.startsWith("data:")) data.push(line.slice(5).replace(/^ /, ""));
      }
      if (data.length) out.push({ type: "data", data: data.join("\n") });
    }
    return out;
  }
}
