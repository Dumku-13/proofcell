import { readFileSync } from 'node:fs';
import Book from '../models/book.model.js';

const limits = JSON.parse(readFileSync(new URL('../config/limits.json', import.meta.url)));

class BookService {
  search(q, page) {
    const filter = q ? { title: { $regex: q, $options: 'i' } } : {};
    return Book.find(filter)
      .sort({ _id: 1 })
      .skip((page - 1) * limits.pageSize)
      .limit(limits.pageSize)
      .lean();
  }

  find(id) {
    return Book.findById(id).lean();
  }

  add(book) {
    return Book.create({ _id: Date.now(), stock: 0, ...book });
  }

  remove(id) {
    return Book.deleteOne({ _id: id });
  }
}

export default new BookService();
