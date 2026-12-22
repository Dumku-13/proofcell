import mongoose from 'mongoose';
import { asyncHandler } from '../utils/async-handler.js';

export const listAuthors = asyncHandler(async (req, res) => {
  res.json(await mongoose.connection.collection('authors').find().toArray());
});
