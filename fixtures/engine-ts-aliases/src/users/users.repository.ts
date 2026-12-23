import { Store } from '@/shared/store.js';
import type { User } from '@/shared/result.js';

export class UserRepository extends Store<User> {
  constructor() {
    super('user');
  }
}
