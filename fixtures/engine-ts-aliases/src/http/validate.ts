import type { RequestHandler } from 'express';
import type { ZodSchema } from 'zod';
import { HttpError, Status } from '@/shared/result.js';

export const validate =
  (schema: ZodSchema): RequestHandler =>
  (req, _res, next) => {
    const parsed = schema.safeParse(req.body);
    if (!parsed.success) return next(new HttpError(Status.Invalid, parsed.error.message));
    req.body = parsed.data;
    next();
  };
