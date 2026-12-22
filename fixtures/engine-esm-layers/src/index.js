import mongoose from 'mongoose';
import env from './config/env.js';
import { createApp } from './app.js';

async function main() {
  await mongoose.connect(env.mongoUrl);
  const app = createApp();
  app.listen(env.port, () => console.log(`books api on ${env.port}`));
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
