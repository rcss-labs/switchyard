// The replica set of one, its users and its data. Run once on the server's own computer, where
// MongoDB lets the first user be made without one. The passwords come from a file.
const fs = require('fs');
const passwords = JSON.parse(fs.readFileSync('/run/sy/passwords.json', 'utf8'));
const address = 'mongodb://localhost:27017/admin?directConnection=true&tls=true&tlsCAFile=/certs/ca.pem';

let admin = new Mongo(address).getDB('admin');
admin.runCommand({ replSetInitiate: { _id: 'rs0', members: [{ _id: 0, host: 'mongo:27017' }] } });
for (let i = 0; !admin.hello().isWritablePrimary; i++) {
  if (i > 300) throw new Error('the replica set of one did not become primary');
  sleep(100);
}
admin.createUser({ user: 'admin', pwd: passwords.admin, roles: ['root'] });
admin = new Mongo(address).getDB('admin');
admin.auth('admin', passwords.admin);

const shop = admin.getSiblingDB('shop');
shop.orders.insertMany(Array.from({ length: 10000 }, (_, n) =>
  ({ _id: n + 1, state: n % 10 === 0 ? 'stuck' : 'done', email: `person${n + 1}@example.invalid` })));
shop.orders.createIndex({ state: 1 });
// In `admin`, where `yard` logs in, with the role on `shop` alone.
admin.createUser({ user: 'reader', pwd: passwords.reader, roles: [{ role: 'read', db: 'shop' }] });
admin.createUser({ user: 'writer', pwd: passwords.writer, roles: [{ role: 'readWrite', db: 'shop' }] });
