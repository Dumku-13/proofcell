// Fixed twin of vuln-express/templates.js: a safe renderer. `{{ name }}` is
// only ever a plain property lookup in the given data, never an evaluated
// expression, so there is no eval-like call here for request input to
// reach at all, and nothing a caller's own `{{ }}` block could do beyond
// naming a data key that is not there.
function render(template, data) {
  return template.replace(/\{\{(.*?)\}\}/g, (_, name) => {
    const key = name.trim();
    return Object.prototype.hasOwnProperty.call(data, key) ? String(data[key]) : "";
  });
}

module.exports = { render };
