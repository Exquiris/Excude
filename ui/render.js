// Rendering is shared by the dashboard and the DOM tests. All model text is
// treated as untrusted, including Markdown HTML and patch lines.
(function (root) {
  "use strict";
  function markdown(target, source) {
    const win = target.ownerDocument.defaultView;
    if (!win.marked || !win.DOMPurify) {
      target.textContent = source;
      return;
    }
    const html = win.marked.parse(String(source || ""), { gfm: true, breaks: false });
    target.innerHTML = win.DOMPurify.sanitize(html, {
      FORBID_TAGS: ["img", "iframe", "style", "form", "video", "audio"],
      FORBID_ATTR: ["style"],
    });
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
  const api = { markdown, patch };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  if (root) root.ExcudeRender = api;
})(typeof window !== "undefined" ? window : null);
