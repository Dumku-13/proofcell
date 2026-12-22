import mongoose from 'mongoose';

const bookSchema = new mongoose.Schema(
  { _id: Number, title: String, author: String, stock: Number, owner: String },
  { versionKey: false },
);

export default mongoose.model('Book', bookSchema);
