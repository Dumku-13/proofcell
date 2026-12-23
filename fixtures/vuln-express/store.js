// INTENTIONALLY VULNERABLE. Proofcell test fixture. Never deploy this.
// A tiny stand-in for a MongoDB-style store: records are plain objects, and
// a query is matched field by field, operators included. Real drivers do
// the same for every field unless the caller first makes sure it is a
// plain scalar.
const records = [
  { id: 1, name: "alice", pin: "4242" },
  { id: 2, name: "bob", pin: "1337" },
];

function matches(record, query) {
  return Object.entries(query).every(([key, condition]) => {
    const value = record[key];
    if (condition && typeof condition === "object" && !Array.isArray(condition)) {
      if ("$ne" in condition) return value !== condition.$ne;
      if ("$gt" in condition) return value > condition.$gt;
      if ("$regex" in condition) return new RegExp(condition.$regex).test(value);
      return false;
    }
    return value === condition;
  });
}

function find(query) {
  return records.find((record) => matches(record, query));
}

module.exports = { records, find };
