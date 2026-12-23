import bookService from '../services/books.service.js';
import { asyncHandler } from '../utils/async-handler.js';

export const list = asyncHandler(async (req, res) => {
  const { q, page = 1 } = req.query;
  res.json(await bookService.search(q, Number(page)));
});

export const show = asyncHandler(async (req, res) => {
  const book = await bookService.find(Number(req.params.id));
  if (!book) return res.status(404).json({ error: 'no such book' });
  res.json(book);
});

export const create = asyncHandler(async (req, res) => {
  const { title, author } = req.body;
  res.status(201).json(await bookService.add({ title, author, owner: req.user.sub }));
});

export const remove = asyncHandler(async (req, res) => {
  await bookService.remove(Number(req.params.id));
  res.status(204).end();
});
