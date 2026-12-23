import express, { type Express } from 'express';
import { errors } from '@/http/errors.js';
import { usersRouter } from '@/users/users.router.js';

export const buildApp = (): Express => {
  const app = express();
  app.use(express.json());
  app.use('/users', usersRouter);
  app.use(errors);
  return app;
};
