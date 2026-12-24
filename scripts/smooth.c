// Does moving jobs to the slower cores make an app in front smoother, and what does it cost?
// Of six busy jobs 6, 2, 1 or 0 may use the fast cores, in 32 short windows, while a pretend
// app needs 3 ms of work for each frame.
// cc -O1 -o /tmp/smooth scripts/smooth.c && /tmp/smooth   takes about a minute
// Prints for each window: jobs on the fast cores, % of late frames, typical and 99% delay in ms,
// swap in MB/s, and the work that all jobs did per second
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <signal.h>
#include <time.h>
#include <pthread/qos.h>
#include <sys/resource.h>
#include <libproc.h>
#include <mach/mach.h>
#include <sys/mman.h>
static double now(){return clock_gettime_nsec_np(CLOCK_UPTIME_RAW)/1e6;}
static volatile double x=1;
static void burn(long n){for(long i=0;i<n;i++)x=x*1.0000001+1e-9;}
static int cmp(const void*a,const void*b){double d=*(double*)a-*(double*)b;return d>0?1:d<0?-1:0;}


static double swapmb(){vm_statistics64_data_t v;mach_msg_type_number_t n=HOST_VM_INFO64_COUNT;host_statistics64(mach_host_self(),HOST_VM_INFO64,(void*)&v,&n);return (v.swapins+v.swapouts)*(double)getpagesize()/1e6;}
static double all(volatile long*d){double n=0;for(int i=0;i<6;i++)n+=d[i];return n;}
int main(){pid_t k[6];volatile long*done=mmap(0,4096,PROT_READ|PROT_WRITE,MAP_ANON|MAP_SHARED,-1,0);pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE,0);long per;double best=1e9;
 for(int i=0;i<30;i++){double t=now();burn(200000);double d=now()-t;if(d<best)best=d;}per=200000*3/best;
 for(int i=0;i<6;i++)if(!(k[i]=fork())){pthread_set_qos_class_self_np(QOS_CLASS_DEFAULT,0);alarm(90);for(;;){burn(100000);done[i]++;}}
 static const int order[8]={6,2,1,0,0,1,2,6};
 for(int w=0;w<32;w++){int on=order[w%8];for(int i=0;i<6;i++)setpriority(PRIO_DARWIN_PROCESS,k[i],i<on?0:PRIO_DARWIN_BG);
  usleep(300000);double sw=swapmb(),s=now(),work=all(done);static double l[999];int q=0,bad=0;
  while(now()-s<1500){double t=now();usleep(5000);burn(per);l[q++]=now()-t-8;}
  sw=(swapmb()-sw)/1.5;work=(all(done)-work)/1.5;qsort(l,q,sizeof*l,cmp);for(int i=0;i<q;i++)bad+=l[i]>8;
  printf("%d %.1f %.1f %.1f %.0f %.0f\n",on,100.0*bad/q,l[q/2],l[q*99/100],sw,work);fflush(stdout);}
 for(int i=0;i<6;i++)kill(k[i],SIGKILL);}
