db.books.insertMany([
  { _id: 1, title: 'Dune', author: 'Herbert', stock: 3 },
  { _id: 2, title: 'Emma', author: 'Austen', stock: 0 },
]);
db.authors.insertMany([{ _id: 1, name: 'Herbert' }]);
