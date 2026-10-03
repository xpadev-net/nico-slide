import { describe, it, expect } from "vitest";
import { formatComment } from "./renderer";
describe("comment adapter", () => {
  it("maps monotonic time, position and literal untrusted text", () => {
    const c = formatComment(
      {
        id: "a",
        text: "<script>🎉</script>",
        color: "cyan",
        size: "big",
        position: "top",
      },
      2,
      12345,
    );
    expect(c.vpos).toBe(1414);
    expect(c.content).toBe("<script>🎉</script>");
    expect(c.mail).toEqual(["cyan", "big", "ue"]);
    expect(c.owner).toBe(false);
  });
});
