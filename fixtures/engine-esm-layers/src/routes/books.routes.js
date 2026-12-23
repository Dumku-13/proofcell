import { Router } from 'express';
import * as books from '../controllers/books.controller.js';
import { authenticate, requireRole } from '../middleware/auth.js';

const router = Router();

router.get('/', books.list);
router
  .route('/:id')
  .get(books.show)
  .delete(authenticate, requireRole('admin'), books.remove);
router.post('/', authenticate, books.create);

export default router;
