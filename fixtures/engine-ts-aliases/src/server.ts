import { buildApp } from '@/app.js';
import { config } from '@config';

buildApp().listen(config.port, () => console.log(`users api on ${config.port}`));
