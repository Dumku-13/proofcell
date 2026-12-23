import { z } from 'zod';

export const newUser = z.object({
  id: z.string().regex(/^\d+$/),
  name: z.string().min(1).max(50),
});
