// Only for the disposable MongoDB container. Run with mongosh on loopback.
const admin = db.getSiblingDB("admin");
if (!process.env.AMBER_TEST_MONGO_PASSWORD) throw new Error("Missing reader password");
if (!admin.auth("amber_admin",process.env.MONGO_INITDB_ROOT_PASSWORD)) throw new Error("Login failed");
const testDb = db.getSiblingDB("amber_workflows");
testDb.orders.insertMany([
  { _id: new ObjectId("645000000000000000000001"), status:"paid", store:"서울", amount:25, nested:{label:"커피🍊"}, created:new Date("2026-02-01T07:10:15Z") },
  { _id: new ObjectId("645000000000000000000002"), status:"refunded", store:"서울", amount:10, nested:{label:"케이크"}, detail:null },
  { _id: new ObjectId("645000000000000000000003"), status:"paid", store:"부산", amount:35, nested:{label:"녹차"}, tags:["hot","fruit"] }
]);
testDb.orders.createIndex({status:1, amount:-1});
testDb.createCollection("empty");
testDb.createView("paid_orders","orders",[{$match:{status:"paid"}}]);
admin.createUser({user:"amber_reader",pwd:process.env.AMBER_TEST_MONGO_PASSWORD,roles:[{role:"read",db:"amber_workflows"}]});
print(db.version(),testDb.orders.countDocuments({}));
