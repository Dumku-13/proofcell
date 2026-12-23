import { Router } from 'express';
import { listAuthors } from '../controllers/authors.controller.js';

const router = Router();
router.get('/', listAuthors);

export default router;
