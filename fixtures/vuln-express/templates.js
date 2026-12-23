// INTENTIONALLY VULNERABLE. Proofcell test fixture. Never deploy this.
// A tiny, naive template renderer: `{{ expr }}` is evaluated as a plain JS
// expression against the given data. A real engine is compiled once from a
// fixed template on disk; the vulnerability here is letting request input
// become part of the *template text* itself, not only its data, so the
// caller's own `{{ }}` blocks get evaluated too.
function render(template, data) {
  return template.replace(/\{\{(.*?)\}\}/g, (_, expr) => {
    try {
      const names = Object.keys(data);
      const values = Object.values(data);
      // eslint-disable-next-line no-new-func
      const fn = new Function(...names, `return (${expr});`);
      return String(fn(...values));
    } catch {
      return "";
    }
  });
}

module.exports = { render };
