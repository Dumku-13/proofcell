export const notFound = (req, res) => res.status(404).json({ error: 'not found' });

export const errorHandler = (error, req, res, next) => {
  console.error(error);
  res.status(500).json({ error: 'something went wrong' });
};
