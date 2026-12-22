import defaults from './defaults.json' with { type: 'json' };

export const config = {
  port: Number(process.env.PORT ?? 3000),
  redisUrl: process.env.REDIS_URL ?? 'redis://localhost:6379',
  greeting: defaults.greeting,
};
