const amqp = require('amqplib');

const url = process.env.AMQP_URL || 'amqp://localhost';
let channel = null;

// Connects in the background and keeps trying, so the API can serve reads without it.
async function connect() {
  try {
    const connection = await amqp.connect(url);
    connection.on('error', () => {});
    connection.on('close', () => {
      channel = null;
      setTimeout(connect, 2000);
    });
    channel = await connection.createChannel();
  } catch (error) {
    console.error('queue unavailable:', error.code ?? error.message);
    setTimeout(connect, 2000);
  }
}
connect();

exports.publish = (name, message) => {
  if (!channel) return false;
  return channel.sendToQueue(name, Buffer.from(JSON.stringify(message)));
};
