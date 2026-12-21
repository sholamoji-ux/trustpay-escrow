import { randomUUID } from 'crypto';
import { logger } from '../../shared/utils/logger.js';
import { buildProjectLink, createNotification, dispatchNotification, getUserNotificationPreferences, type NotificationInterval } from '../notifications/notification.service.js';
import { milestoneRepository } from '../../shared/repositories/index.js';
import {
  distributedLock,
  DistributedLockManager,
  type LockLease,
} from '../../shared/utils/distributedLock.js';

const SEVEN_DAYS_MS = 7 * 24 * 60 * 60 * 1000;

interface ReminderWindow {
  interval: NotificationInterval;
  marker: number;
  maxHoursRemaining: number;
  buildCopy: (milestoneTitle: string, projectTitle: string) => { title: string; message: string };
}

/** Ordered from most urgent to earliest so the most urgent eligible enabled window wins. */
export const TIMELOCK_REMINDER_WINDOWS: ReminderWindow[] = [
  {
    interval: '2h',
    marker: 7,
    maxHoursRemaining: 2,
    buildCopy: (milestoneTitle, projectTitle) => ({
      title: 'Urgent Final Warning: 2 Hours to Auto-Release 🚨',
      message: `Urgent: Milestone '${milestoneTitle}' for project '${projectTitle}' will automatically release escrow funds to the freelancer within 2 hours if no action is taken.`,
    }),
  },
  {
    interval: '24h',
    marker: 6,
    maxHoursRemaining: 24,
    buildCopy: (milestoneTitle, projectTitle) => ({
      title: 'Final Warning: 24 Hours to Auto-Release 🚨',
      message: `Final Warning: Milestone '${milestoneTitle}' for project '${projectTitle}' will automatically release escrow funds to the freelancer in 24 hours if no action is taken.`,
    }),
  },
  {
    interval: '3d',
    marker: 4,
    maxHoursRemaining: 72,
    buildCopy: (milestoneTitle, projectTitle) => ({
      title: 'Milestone Review Reminder (3 Days Left) ⏳',
      message: `Milestone '${milestoneTitle}' for project '${projectTitle}' has 3 days remaining before escrow funds are automatically released.`,
    }),
  },
  {
    interval: '7d',
    marker: 1,
    maxHoursRemaining: 168,
    buildCopy: (milestoneTitle, projectTitle) => ({
      title: 'Milestone Submitted — 7-Day Review Window Started ⏳',
      message: `Milestone '${milestoneTitle}' for project '${projectTitle}' has entered its 7-day auto-release review window.`,
    }),
  },
];

export const AUTO_RELEASE_LOCK_KEY = 'trustpay:lock:auto-release';
const DEFAULT_LOCK_TTL_MS = 10 * 60 * 1000;

export interface AutoReleaseLockOptions {
  lockManager?: DistributedLockManager;
  lockKey?: string;
  lockTtlMs?: number;
  ownerToken?: string;
}

export const checkAndProcessTimelockReminders = async (
  options?: AutoReleaseLockOptions
): Promise<boolean> => {
  const lockManager = options?.lockManager ?? distributedLock;
  const lockKey = options?.lockKey ?? AUTO_RELEASE_LOCK_KEY;
  const lockTtlMs = options?.lockTtlMs ?? DEFAULT_LOCK_TTL_MS;
  const ownerToken = options?.ownerToken ?? randomUUID();

  const lease = await lockManager.acquireOrRenew(lockKey, ownerToken, lockTtlMs);
  if (!lease) {
    return false;
  }

  try {
    const { data: activeMilestones, error } = await milestoneRepository.findSubmittedForReminders();

    if (error) {
      if (error.message?.includes('column') || error.message?.includes('does not exist')) {
        logger.warn('Timelock reminder skipped: milestones.submitted_at column missing in schema.');
      } else {
        logger.error('Error fetching active submitted milestones for reminders:', error);
      }
      return true;
    }

    if (!activeMilestones || activeMilestones.length === 0) {
      return true;
    }

    const now = Date.now();

    for (const milestone of activeMilestones) {
      if (!milestone.submitted_at) continue;
      const submittedAtMs = new Date(milestone.submitted_at).getTime();
      const autoReleaseMs = milestone.auto_release_at
        ? new Date(milestone.auto_release_at).getTime()
        : submittedAtMs + SEVEN_DAYS_MS;
      const hoursRemaining = (autoReleaseMs - now) / (1000 * 60 * 60);

      // Already expired — auto-release worker handles it.
      if (!Number.isFinite(hoursRemaining) || hoursRemaining <= 0) continue;

      const lastReminderDay = milestone.last_reminder_day || 0;
      const clientAddress = milestone.projects?.client?.stellar_address;
      const projectTitle = milestone.projects?.title || 'Project';

      if (!clientAddress) continue;

      const prefs = await getUserNotificationPreferences(clientAddress);

      const selectedWindow = TIMELOCK_REMINDER_WINDOWS.find(
        (w) =>
          hoursRemaining <= w.maxHoursRemaining &&
          lastReminderDay < w.marker &&
          prefs.intervals[w.interval] === true
      );

      if (selectedWindow) {
        const { title, message } = selectedWindow.buildCopy(milestone.title, projectTitle);

        await dispatchNotification({
          recipient_address: clientAddress,
          sender_address: milestone.projects?.freelancer?.stellar_address || undefined,
          project_id: milestone.project_id,
          type: 'milestone_submitted',
          title,
          message,
          link: buildProjectLink(milestone.project_id),
          interval: selectedWindow.interval,
        });

        await milestoneRepository.updateLastReminderDay(
          milestone.id,
          selectedWindow.marker
        );

        logger.info(
          `Sent '${selectedWindow.interval}' timelock reminder (marker ${selectedWindow.marker}) to client for milestone ${milestone.id}`
        );
      }
    }
    return true;
  } catch (err: any) {
    logger.error('Unexpected error in timelock reminder service:', err);
    return true;
  } finally {
    // If no persistent ownerToken was supplied, release the one-shot lock immediately
    if (!options?.ownerToken) {
      await lockManager.release(lease);
    }
  }
};

export const checkAndProcessAutoReleases = async (
  options?: AutoReleaseLockOptions
): Promise<boolean> => {
  const lockManager = options?.lockManager ?? distributedLock;
  const lockKey = options?.lockKey ?? AUTO_RELEASE_LOCK_KEY;
  const lockTtlMs = options?.lockTtlMs ?? DEFAULT_LOCK_TTL_MS;
  const ownerToken = options?.ownerToken ?? randomUUID();

  const lease = await lockManager.acquireOrRenew(lockKey, ownerToken, lockTtlMs);
  if (!lease) {
    return false;
  }

  try {
    const nowIso = new Date().toISOString();
    const { data: expiredMilestones, error } = await milestoneRepository.findExpiredForAutoRelease(nowIso);

    if (error) {
      if (error.message?.includes('column') || error.message?.includes('does not exist')) {
        logger.warn('Auto-release worker skipped: milestones.auto_release_at column missing in schema.');
      } else {
        logger.error('Error fetching expired auto-release milestones:', error);
      }
      return true;
    }

    if (!expiredMilestones || expiredMilestones.length === 0) {
      return true;
    }

    logger.info(`Found ${expiredMilestones.length} milestone(s) ready for auto-release.`);

    for (const milestone of expiredMilestones) {
      try {
        const { error: updateErr } = await milestoneRepository.markApproved(milestone.id);

        if (updateErr) {
          logger.error(`Failed to auto-release milestone ${milestone.id}:`, updateErr);
          continue;
        }

        logger.info(`Successfully auto-released milestone ${milestone.id} ('${milestone.title}')`);

        const projectTitle = milestone.projects?.title || 'Project';
        const freelancerAddr = milestone.projects?.freelancer?.stellar_address;
        const clientAddr = milestone.projects?.client?.stellar_address;

        if (freelancerAddr) {
          await createNotification({
            recipient_address: freelancerAddr,
            sender_address: clientAddr || undefined,
            project_id: milestone.project_id,
            type: 'milestone_approved',
            title: 'Milestone Auto-Released! ⏳💰',
            message: `The 7-day review timelock for milestone '${milestone.title}' on '${projectTitle}' has expired. Escrow funds can now be released directly on-chain!`,
            link: buildProjectLink(milestone.project_id),
          });
        }

        if (clientAddr) {
          await createNotification({
            recipient_address: clientAddr,
            sender_address: freelancerAddr || undefined,
            project_id: milestone.project_id,
            type: 'milestone_approved',
            title: 'Milestone Timelock Expired',
            message: `Milestone '${milestone.title}' for project '${projectTitle}' was auto-released after the 7-day review period expired.`,
            link: buildProjectLink(milestone.project_id),
          });
        }
      } catch (itemErr) {
        logger.error(`Error processing milestone auto-release for ${milestone.id}:`, itemErr);
      }
    }
    return true;
  } catch (err: any) {
    logger.error('Unexpected error in auto-release service:', err);
    return true;
  } finally {
    if (!options?.ownerToken) {
      await lockManager.release(lease);
    }
  }
};

/**
 * Leader-elected background worker that runs timelock reminder and auto-release cycles.
 * Only one replica holds the distributed lease at any moment; standbys take over within one lease TTL.
 */
export class AutoReleaseWorker {
  private readonly intervalMs: number;
  private readonly lockManager: DistributedLockManager;
  private readonly lockKey: string;
  private readonly lockTtlMs: number;
  private readonly ownerToken: string;
  private timer: NodeJS.Timeout | null = null;
  private activeLease: LockLease | null = null;

  constructor(options?: {
    intervalMs?: number;
    lockManager?: DistributedLockManager;
    lockKey?: string;
    lockTtlMs?: number;
    ownerToken?: string;
  }) {
    this.intervalMs = options?.intervalMs ?? 5 * 60 * 1000;
    this.lockManager = options?.lockManager ?? distributedLock;
    this.lockKey = options?.lockKey ?? AUTO_RELEASE_LOCK_KEY;
    this.lockTtlMs = options?.lockTtlMs ?? Math.max(this.intervalMs * 2, 10000);
    this.ownerToken = options?.ownerToken ?? randomUUID();
  }

  public async runTick(): Promise<boolean> {
    const lease = await this.lockManager.acquireOrRenew(
      this.lockKey,
      this.ownerToken,
      this.lockTtlMs
    );
    if (!lease) {
      this.activeLease = null;
      return false;
    }
    this.activeLease = lease;

    const lockOpts: AutoReleaseLockOptions = {
      lockManager: this.lockManager,
      lockKey: this.lockKey,
      lockTtlMs: this.lockTtlMs,
      ownerToken: this.ownerToken,
    };

    await checkAndProcessTimelockReminders(lockOpts);
    await checkAndProcessAutoReleases(lockOpts);
    return true;
  }

  public start(): NodeJS.Timeout {
    if (this.timer) return this.timer;
    logger.info(
      `Starting Auto-Release Timelock worker & daily reminder checks (every ${this.intervalMs / 1000}s)...`
    );

    void this.runTick();

    this.timer = setInterval(async () => {
      await this.runTick();
    }, this.intervalMs);

    if (typeof this.timer.unref === 'function') {
      this.timer.unref();
    }

    return this.timer;
  }

  public async stop(): Promise<void> {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
    if (this.activeLease) {
      const lease = this.activeLease;
      this.activeLease = null;
      await this.lockManager.release(lease);
    }
  }
}

export const startAutoReleaseWorker = (
  intervalMs: number = 5 * 60 * 1000,
  options?: { lockManager?: DistributedLockManager; lockKey?: string; lockTtlMs?: number }
): NodeJS.Timeout => {
  const worker = new AutoReleaseWorker({ intervalMs, ...options });
  return worker.start();
};
