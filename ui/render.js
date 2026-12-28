// Rendering is shared by the dashboard and the DOM tests. All model text is
// treated as untrusted, including Markdown HTML and patch lines.
(function (root) {
  "use strict";
  function markdown(target, source, focus = 0, end = focus) {
    const win = target.ownerDocument.defaultView;
    if (!win.marked || !win.DOMPurify) {
      target.textContent = source;
      return;
    }
    const text = String(source || "").replace(/\r\n?/g, "\n");
    const options = { gfm: true, breaks: false };
    const sanitize = html => win.DOMPurify.sanitize(html, {
      FORBID_TAGS: ["img", "iframe", "style", "form", "video", "audio"],
      FORBID_ATTR: ["style"],
    });
    target.replaceChildren();
    if (Number.isSafeInteger(focus) && focus > 0) {
      // Markdown tokens retain their source text, including multiline blocks.
      // Locate the block containing the requested source line.
      const tokens = win.marked.lexer(text, options);
      let offset = 0, currentLine = 1, marked = false;
      for (const token of tokens) {
        const start = text.indexOf(token.raw, offset);
        if (start < 0) continue;
        const stop = start + token.raw.length;
        currentLine += (text.slice(offset, start).match(/\n/g) || []).length;
        const first = currentLine;
        const newlineCount = (token.raw.match(/\n/g) || []).length;
        const last = first + newlineCount -
          (token.raw.endsWith("\n") ? 1 : 0);
        offset = stop;
        currentLine += newlineCount;
        const html = sanitize(win.marked.parser([token], options));
        const block = target.ownerDocument.createElement("div");
        block.innerHTML = html;
        const hasContent = token.type !== "space" && !!block.textContent.trim();
        if (!marked && hasContent && focus <= Math.max(first, last)) {
          const marker = target.ownerDocument.createElement("div");
          marker.className = "markdown-line-marker";
          marker.textContent = "Source " + (end > focus ? "lines " + focus + "–" + end : "line " + focus);
          target.append(marker);
          block.className = "markdown-line-target";
          marked = true;
        }
        target.append(block);
      }
      if (!marked) {
        const marker = target.ownerDocument.createElement("div");
        marker.className = "markdown-line-marker";
        marker.textContent = "Source line " + focus + " is outside this document.";
        target.prepend(marker);
      }
    } else {
      target.innerHTML = sanitize(win.marked.parse(text, options));
    }
    for (const link of target.querySelectorAll("a")) {
      link.setAttribute("rel", "noopener noreferrer");
      link.setAttribute("target", "_blank");
    }
  }

  function patch(target, source, truncated = false) {
    const doc = target.ownerDocument;
    target.replaceChildren();
    let body, oldLine = 0, newLine = 0;
    function section(name) {
      const details = doc.createElement("details");
      details.className = "patch-file";
      details.open = !target.children.length;
      const heading = doc.createElement("summary");
      heading.textContent = name;
      body = doc.createElement("div");
      body.className = "patch-lines";
      details.append(heading, body);
      target.append(details);
    }
    for (const line of String(source || "").split("\n")) {
      if (line.startsWith("diff --git ")) section(line.slice(11));
      if (!body) section("Changes");
      const hunk = line.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/);
      if (hunk) { oldLine = Number(hunk[1]); newLine = Number(hunk[2]); }
      const header = /^(diff --git |index |--- |\+\+\+ |@@|\\ No newline)/.test(line);
      const kind = header ? "meta" : line.startsWith("+") ? "added" : line.startsWith("-") ? "removed" : "context";
      const row = doc.createElement("div");
      row.className = "patch-line " + kind;
      const old = doc.createElement("span"), next = doc.createElement("span"), text = doc.createElement("code");
      old.textContent = !header && !line.startsWith("+") ? String(oldLine++) : "";
      next.textContent = !header && !line.startsWith("-") ? String(newLine++) : "";
      text.textContent = line || " ";
      row.append(old, next, text);
      body.append(row);
    }
    if (truncated) {
      const note = doc.createElement("p");
      note.textContent = "Patch truncated at 120,000 bytes. Inspect the worktree for the complete diff.";
      target.append(note);
    }
  }
  function source(target, content, focus = 0, end = focus) {
    const doc = target.ownerDocument;
    target.replaceChildren();
    target.className = "source-lines";
    const lines = String(content || "").split("\n");
    const limit = Math.min(lines.length, 15000);
    let selected;
    for (let i = 0; i < limit; i++) {
      const row = doc.createElement("div");
      row.className = "source-line" + (focus && i + 1 >= focus && i + 1 <= end ? " focused" : "");
      const number = doc.createElement("span"), code = doc.createElement("code");
      number.textContent = String(i + 1);
      code.textContent = lines[i] || " ";
      row.append(number, code);
      target.append(row);
      if (i + 1 === focus) selected = row;
    }
    if (limit < lines.length) {
      const note = doc.createElement("p");
      note.textContent = "Display limited to the first 15,000 lines.";
      target.append(note);
    }
    return selected;
  }
  const api = { markdown, patch, source };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  if (root) root.ExcudeRender = api;
})(typeof window !== "undefined" ? window : null);
