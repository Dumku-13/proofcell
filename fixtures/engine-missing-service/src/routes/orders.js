const express = require('express');
const payments = require('../services/payments');
const queue = require('../services/queue');

const router = express.Router();
const orders = new Map([['1', { id: '1', total: 40 }]]);

router.get('/:id', (req, res) => {
  const order = orders.get(req.params.id);
  if (!order) return res.status(404).json({ error: 'no such order' });
  res.json(order);
});

router.post('/', async (req, res) => {
  const order = { id: String(orders.size + 1), total: Number(req.body.total) };
  if (!queue.publish('orders', order)) {
    return res.status(503).json({ error: 'the order queue is not available' });
  }
  orders.set(order.id, order);
  res.status(201).json(order);
});

router.post('/:id/pay', async (req, res) => {
  try {
    res.json(await payments.charge(req.params.id, req.body.card));
  } catch (error) {
    console.error('payment failed:', error.cause?.code ?? error.message);
    res.status(502).json({ error: 'payment provider unreachable' });
  }
});

module.exports = router;
