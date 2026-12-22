import type { ErrorRequestHandler } from 'express';
import { HttpError } from '@/shared/result.js';

export const errors: ErrorRequestHandler = (error, _req, res, _next) => {
  const status = error instanceof HttpError ? error.status : 500;
  res.status(status).json({ error: status === 500 ? 'something went wrong' : error.message });
};
