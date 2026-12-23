// Fixed twin of vuln-express/store.js: a plain-scalar match only, never an
// operator query, so a caller cannot shape the condition itself.
const records = [
  { id: 1, name: "alice", pin: "4242" },
  { id: 2, name: "bob", pin: "1337" },
];

function find(name, pin) {
  return records.find((record) => record.name === name && record.pin === pin);
}

module.exports = { records, find };
