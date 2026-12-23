import { parentPort, workerData } from 'node:worker_threads';
import { SecretAndDataStore } from './secretStore';

// Only the startup and archive views require parsing the whole collection.
const store = new SecretAndDataStore(workerData.dir);
const rooms = workerData.archive ? store.archivedRooms() : store.listRooms();
parentPort!.postMessage({ rooms, damaged: store.damagedRooms(workerData.archive) });
