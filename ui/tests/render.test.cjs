const test = require("node:test");
const assert = require("node:assert/strict");
const { JSDOM } = require("jsdom");
const { markdown, patch } = require("../render.js");

function page() {
  const { window } = new JSDOM("<main></main>", { url: "http://localhost/" });
  window.marked = require("../vendor/marked.umd.js");
  window.DOMPurify = require("../vendor/purify.min.js")(window);
  return window.document.querySelector("main");
}

test("renders Markdown tables and strips executable HTML", () => {
  const main = page();
  markdown(main, "# Handover\n\n| Item | Result |\n| --- | --- |\n| Tests | Pass |\n\n<img src=x onerror=alert(1)>\n\n<script>alert(1)</script>\n\n[bad](javascript:alert(1))");
  assert.equal(main.querySelector("h1").textContent, "Handover");
  assert.equal(main.querySelector("td").textContent, "Tests");
  assert.equal(main.querySelector("script, img, [onerror], a[href^='javascript:']"), null);
});

test("patch lines preserve code as text and show old and new numbers", () => {
  const main = page();
  patch(main, "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -4,2 +4,2 @@\n-old\n+<script>bad</script>\n same");
  assert.equal(main.querySelector(".removed span").textContent, "4");
  assert.equal(main.querySelector(".added span:nth-child(2)").textContent, "4");
  assert.equal(main.querySelector(".added code").textContent, "+<script>bad</script>");
  assert.equal(main.querySelector("script"), null);
});

test("Markdown line references highlight the rendered block safely", () => {
  const main = page();
  markdown(main, "# Intro\n\nFirst line\nsecond line with **bold**\n\n<script>alert(1)</script>\n", 4);
  assert.equal(main.querySelector(".markdown-line-marker").textContent, "Source line 4");
  assert.equal(main.querySelector(".markdown-line-target strong").textContent, "bold");
  assert.equal(main.querySelector("script"), null);
});
