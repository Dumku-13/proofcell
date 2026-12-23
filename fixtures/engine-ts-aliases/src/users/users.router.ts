import { Router, type Request, type Response } from 'express';
import { config } from '@config';
import { validate } from '@/http/validate.js';
import { HttpError, Status } from '@/shared/result.js';
import { UserRepository } from './users.repository.js';
import { newUser } from './users.schema.js';

const users = new UserRepository();
export const usersRouter: Router = Router();

usersRouter.get('/:id', async (req: Request<{ id: string }>, res: Response) => {
  const user = await users.find(req.params.id);
  if (!user) throw new HttpError(Status.NotFound, 'no such user');
  res.json({ ...user, greeting: config.greeting });
});

usersRouter.post('/', validate(newUser), async (req: Request, res: Response) => {
  const { id, name } = req.body;
  await users.save({ id, name });
  res.status(201).json({ id, name });
});
