const required = (name) => {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set`);
  return value;
};

export default {
  port: Number(process.env.PORT ?? 3000),
  mongoUrl: required('MONGODB_URI'),
  jwtSecret: required('JWT_SECRET'),
};
