import { Router } from 'express';
import authors from './authors.routes.js';
import books from './books.routes.js';

const router = Router();
router.use('/books', books);
router.use('/authors', authors);

export default router;
