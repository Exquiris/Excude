"use strict";
(() => {
  const id = new URLSearchParams(location.search).get("project");
  if (!id) return;
  const original = window.fetch.bind(window);
  window.fetch = (input, options = {}) => {
    if (typeof input === "string" && input.startsWith("/api/") && !input.startsWith("/api/factory")) {
      const headers = new Headers(options.headers || {});
      headers.set("X-Excude-Project", id);
      return original(input, {...options, headers});
    }
    return original(input, options);
  };
})();
