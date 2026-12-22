import { Redis } from 'ioredis';
import { config } from '@config';

export abstract class Store<T extends { id: string }> {
  protected readonly redis = new Redis(config.redisUrl);

  protected constructor(private readonly prefix: string) {}

  async find(id: string): Promise<T | null> {
    const raw = await this.redis.get(`${this.prefix}:${id}`);
    return raw ? (JSON.parse(raw) as T) : null;
  }

  async save(value: T): Promise<void> {
    await this.redis.set(`${this.prefix}:${value.id}`, JSON.stringify(value));
  }
}
