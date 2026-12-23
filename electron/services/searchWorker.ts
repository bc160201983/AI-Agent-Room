import { parentPort, workerData } from 'node:worker_threads';
import { projectPage, projectSearch } from './projectFiles';
import { WorkspaceService } from './workspaceService';

const { root, query, file, options, includeText } = workerData;
if (typeof query === 'string') parentPort!.postMessage(projectSearch(root, query, options,
  workerData.reportProgress ? searchProgress => parentPort!.postMessage({searchProgress}) : undefined));
else if (typeof file === 'string') parentPort!.postMessage(new WorkspaceService().readFile(root, file, options));
else parentPort!.postMessage(projectPage(root, options, includeText));
