const BASE = process.env.PAYMENTS_URL || 'https://api.payments.example.com';

exports.charge = async (orderId, card) => {
  const response = await fetch(`${BASE}/v1/charges`, {
    method: 'POST',
    headers: { authorization: `Bearer ${process.env.PAYMENTS_KEY}` },
    body: JSON.stringify({ orderId, card }),
  });
  return response.json();
};
